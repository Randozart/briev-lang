use crate::ast::{BinaryOpKind, Expr, OutputType, Statement, TopLevel, Type};
use crate::backend::llvm::context::FloatLicence;
use crate::backend::llvm::emit_stmt::emit_statement;
use crate::backend::llvm::helpers::{WordImageCopy, is_float_llvm_type};
use crate::backend::llvm::{
    BOXED_WORD, LlvmBackend, TypedRegister, f32_to_f16_hex, float_to_llvm_hex, float64_to_llvm_hex,
    llvm_type_byte_size, protocol_llvm_type, slice_llvm_type,
};
use crate::type_universe::{ResolvedType, TypeUniverse};
use crate::typechecker::defn_section_name;
use std::collections::HashSet;
use std::fmt::Write;
use std::sync::LazyLock;

/// 2026-08-18 (pooled-member iteration): peel the POOLED-COLUMN wrapper
/// `Vector(inner, [Anonymous(1)])` and split a type into its base name +
/// concrete generic args. A pooled member field (`items` in a pooled obj body)
/// is keyed `{prefix}.items` and typed `Vector(List<Int>, [Anonymous(1)])`;
/// the base/args under the wrapper drive tier-2 iteration and strategy
/// dispatch exactly like a bare `Applied`/`Custom` type.
fn peel_column_type(ty: &crate::ast::Type) -> Option<(String, Vec<crate::ast::Type>)> {
    let ty = match ty {
        crate::ast::Type::Vector(inner, _) => inner.as_ref(),
        other => other,
    };
    match ty {
        crate::ast::Type::Custom(n) => Some((n.clone(), Vec::new())),
        crate::ast::Type::Applied(n, a) => Some((n.clone(), a.clone())),
        _ => None,
    }
}

/// A loop-bound expression plus the emission facts needed to compare it
/// against a counter without assuming a target word width. `llvm_ty` is None
/// for an integer literal (its type is supplied by the comparison context);
/// `unsigned` controls extension when a typed bound is widened.
struct LoopBoundValue {
    value: String,
    llvm_ty: Option<String>,
    unsigned: bool,
}

/// A source integer operand for loop arithmetic: its LLVM width and
/// signedness (used to choose between `sext` and `zext`).
struct LoopInt<'a> {
    ty: &'a str,
    unsigned: bool,
}

/// A counter store's target slot, value, and value width. Grouped so the
/// store helper keeps a small parameter list.
struct LoopCounterStore<'a> {
    native_ty: &'a str,
    value: &'a str,
    value_ty: &'a str,
}

/// Shared state for the accel CPU counted-loop block emission. The fields are
/// borrowed from the enclosing function so the three block emitters can stay
/// small without repeating width resolution.
struct AccelCpuLoopCtx<'a> {
    name: &'a str,
    cfidx: usize,
    native_ty: &'a str,
    unsigned: bool,
    word_ty: &'a str,
    bound: &'a str,
    cptr: &'a str,
}

/// One array group of the probe output-equality gate (loop emission).
struct ProbeArrayLoop<'a> {
    gi: usize,
    fidx: usize,
    count: u64,
    elem: &'a str,
    next: &'a str,
}

/// Arguments for one output-equality-gate element comparison (probe).
/// One comparison group of the output-equality gate: a scalar field compares
/// once, an array field compares in a runtime loop. The work-item counter is
/// skipped (it diverges by design — the GPU lane fast-forwards it).
enum ProbeGroup {
    Scalar {
        fidx: usize,
        elem: String,
    },
    Array {
        fidx: usize,
        count: u64,
        elem: String,
    },
}

struct ProbeCmpArg<'a> {
    elem: &'a str,
    x: &'a str,
    y: &'a str,
    next: &'a str,
}

/// 2026-10-12 (SPEC §8.6.1 Option B): the construction context a tagged
/// `Collection<dyn Trait>` literal builds through — the binding whose frontend
/// decision gates the box shape, the receiver (the collection instance handle
/// + its monomorphized type key), and the two construction members (Init for
/// the first element, InsertAt for the tail).
struct DynBoxCtor<'a> {
    field_name: &'a str,
    trait_name: &'a str,
    type_key: &'a str,
    box_recv: &'a TypedRegister,
    init_member: Option<&'a crate::ast::TopLevel>,
    insert_member: Option<&'a crate::ast::TopLevel>,
}

/// 2026-10-12 (SPEC §8.6.1 Option B): a dyn-typed LOCAL collection literal's
/// boxed-binding record — the caller inserts it into `fun.dyn_boxed_bindings`
/// under its own binding name (the name lives at the call site).
pub(super) struct LocalDynBoxed {
    pub binding: String,
    pub info: crate::analysis::dyn_concrete_sets::DynCollectionInfo,
}

/// Whether a virtual register is actually DEFINED inside the function
/// currently being emitted.
///
/// 2026-11-11 (verify-bodies): a defn body whose every path terminates inside
/// `when` guards leaves `last_expr_reg` allocated but never written — the value
/// lived inside the guard and was returned there. Emitting `ret i64 %t17` for
/// such a stale register produces IR the verifier rejects ("use of undefined
/// value"). Only the current function is searched: register names restart per
/// function, so an earlier function's `%t17` must not count.
fn reg_defined_in_fn(out: &str, reg: &str) -> bool {
    let current = out.rfind("\ndefine ").map_or(0, |i| i + 1);
    out[current..].contains(&format!("{} = ", reg))
}

/// Parameters of an exported definition that are function-typed, with their
/// arity. The host passes a flat C function pointer for each of these, which
/// the export wrapper must adapt to Briev's closure-slot convention.
/// 2026-11-12 (FFI callback ABI).
fn callback_params(d: &crate::ast::Definition) -> Vec<(usize, usize)> {
    d.parameters
        .iter()
        .enumerate()
        .filter_map(|(i, (_, ty))| match ty {
            crate::ast::Type::Function(params, _) => Some((i, params.len())),
            _ => None,
        })
        .collect()
}

/// The trampoline symbol bridging one callback parameter of an export.
fn callback_symbol(export_name: &str, index: usize) -> String {
    format!("{export_name}__c_cb{index}")
}

/// Resolve the boundary LLVM type for parameter `index`: the frontend's
/// boundary table when it has one, else the declared type's LLVM spelling.
fn boundary_type(
    types: &Option<Vec<String>>,
    index: usize,
    fallback_ty: &crate::ast::Type,
    backend: &LlvmBackend,
) -> String {
    types
        .as_ref()
        .and_then(|entries| entries.get(index))
        .cloned()
        .unwrap_or_else(|| backend.llvm_type(fallback_ty))
}

/// Byte size of an LLVM `[N x T]` aggregate type string, recursing into
/// nested arrays. `None` for anything this conservative parser cannot size
/// exactly (structs — padding makes their size layout-dependent — and
/// unknown element spellings); the aggregate-zero-init decision falls back
/// to the plain store on `None`. 2026-10-16 (cpp-vs-briev P1, flaw 1).
fn llvm_aggregate_byte_size(ty: &str) -> Option<u64> {
    let inner = ty.strip_prefix('[')?.strip_suffix(']')?;
    let (count_str, elem) = inner.split_once(" x ")?;
    let count: u64 = count_str.trim().parse().ok()?;
    let elem_bytes = match elem.trim() {
        "float" => 4,
        "double" => 8,
        "ptr" | "i8*" => 8,
        e if e.starts_with('[') => llvm_aggregate_byte_size(e)?,
        e if e.starts_with('i') => e[1..].parse::<u64>().ok().map(|b| b.div_ceil(8))?,
        _ => return None,
    };
    count.checked_mul(elem_bytes)
}

/// Conservative byte size of any LLVM type string the backend emits in
/// `alloca` positions — scalars exact, arrays exact, structs the align-8 sum
/// of their members (over-counts padding, the safe direction for a LIMIT),
/// `%State` the caller-provided field sum. `None` = unknown spelling; the
/// frame-limit checker floors unknowns at 8 bytes. 2026-10-16 (absolute-limit
/// addendum part 1).
pub(crate) fn llvm_type_bytes(ty: &str, state_size: Option<u64>) -> Option<u64> {
    let t = ty.trim();
    match t {
        "i1" => Some(1),
        "i8" => Some(1),
        "i16" => Some(2),
        "i32" => Some(4),
        "float" => Some(4),
        "i64" | "double" | "ptr" | "i8*" => Some(8),
        "%State" => state_size,
        _ if t.starts_with('[') => llvm_aggregate_byte_size(t),
        _ if t.starts_with('{') => {
            // Split top-level commas only (nested braces/brackets).
            let inner = &t[1..t.len() - 1];
            let mut depth = 0i32;
            let mut members: Vec<&str> = Vec::new();
            let mut start = 0usize;
            for (i, ch) in inner.char_indices() {
                match ch {
                    '[' | '{' => depth += 1,
                    ']' | '}' => depth -= 1,
                    ',' if depth == 0 => {
                        members.push(&inner[start..i]);
                        start = i + 1;
                    }
                    _ => {}
                }
            }
            members.push(&inner[start..]);
            let mut total = 0u64;
            for m in members {
                total = total.checked_add(llvm_type_bytes(m, state_size)?.div_ceil(8) * 8)?;
            }
            Some(total)
        }
        _ => None,
    }
}

/// Per-driver options for `emit_body_prologue` — which state resets each
/// body-emission driver performed historically (the helper reproduces each
/// driver's sequence EXACTLY; a flag left false preserves that driver's old
/// behavior byte-for-byte). 2026-10-16 (stability S4).
#[derive(Default)]
struct PrologueOpts {
    /// `ssa_old_int_regs`/`ssa_old_float_regs` clears (reactive emitters).
    reset_ssa_caches: bool,
    /// `clear_locals()` — binding maps, dedup caches, last-value temps.
    /// Callable txns do their own full reset before this prologue.
    clear_locals: bool,
    /// `in_callable_txn = false` (reactive emitters; defns stay callable).
    reset_callable_flag: bool,
    /// `returns_i64 = false; fn_ret_ty = "void"` (standard `@txn_` only).
    reset_return_state: bool,
    /// `terminated = false` (defn and reactive drivers; `emit_async_body`
    /// inherits the caller's state).
    reset_terminated: bool,
}

fn readonly_attr_rejection(
    summary: &crate::hir::EffectSummary,
    def_id: crate::hir::ids::DefId,
) -> Option<String> {
    use crate::hir::MemoryAccess;
    if summary.observable {
        return Some("observable-effect".to_string());
    }
    if let Some(site) = summary.unknown_effect_sites.iter().next() {
        return Some(format!("unknown-effect@{}", site.0));
    }
    if summary.may_escape {
        return Some("may-escape".to_string());
    }
    if !summary.writes.is_empty() {
        return Some("write-effect".to_string());
    }
    // Only reads through this definition's own parameter arguments are
    // compatible with memory(argmem: read). A transitive callee's Param
    // access keeps the callee's DefId and cannot be mapped back to this
    // caller's argument list here, so it is conservatively rejected.
    if summary.reads.iter().any(
        |access| !matches!(access, MemoryAccess::Param { callable, .. } if *callable == def_id),
    ) {
        return Some("read-outside-arguments".to_string());
    }
    None
}

impl LlvmBackend {
    /// 2026-08-04 (compiler-in-Briev): top-level `let` names in a body that are
    /// ASSIGNED later (incl. inside when/if/foreach/sync blocks). Such lets get
    /// an entry-block alloca instead of a bare SSA register, so a reassignment
    /// inside a guard/loop stores into an entry alloca — the old demotion at the
    /// assignment site put the alloca in guard.thenN while the post-guard load
    /// lived in guard.endN (LLVM: "instruction does not dominate all uses").
    /// Only TOP-LEVEL lets are collected (a nested let's alloca would land in
    /// the nested block and re-introduce the same violation).
    pub(crate) fn collect_reassigned_lets(
        stmts: &[Statement],
    ) -> std::collections::HashMap<String, Option<Type>> {
        use std::collections::HashMap;
        // 2026-08-28 (String ABI fix): recurse into EVERY body-carrying
        // statement form. Previously only top-level lets were pre-declared,
        // so `when c { let out = ""; out = out + " "; };` demoted `out` at
        // the ASSIGN SITE (inside guard.then) while the read at guard.end
        // was not dominated — "Instruction does not dominate all uses".
        // Nested lets that are assigned anywhere now pre-declare entry
        // allocas like top-level ones.
        fn collect_lets(s: &Statement, out: &mut std::collections::HashMap<String, Option<Type>>) {
            if let Statement::Let { name, ty, .. } = s {
                // 2026-12-27: a later guarded shadow cannot change the
                // physical width of the enclosing declaration's entry slot.
                out.entry(name.clone()).or_insert_with(|| ty.clone());
            }
        }
        fn walk(
            s: &Statement,
            lets: &mut std::collections::HashMap<String, Option<Type>>,
            assigned: &mut HashSet<String>,
        ) {
            collect_lets(s, lets);
            match s {
                Statement::Assign(Expr::Identifier(name), _) => {
                    assigned.insert(name.clone());
                }
                Statement::ArrowAssign {
                    target: Some(e), ..
                } => {
                    if let Expr::Identifier(name) = e.as_ref() {
                        assigned.insert(name.clone());
                    }
                }
                Statement::Guarded(_, body)
                | Statement::Block(body)
                | Statement::SyncBlock(body)
                | Statement::Defer(body)
                | Statement::Mutex(body) => {
                    for st in body {
                        walk(st, lets, assigned);
                    }
                }
                Statement::Foreach { body, .. } => {
                    for st in body {
                        walk(st, lets, assigned);
                    }
                }
                Statement::Match { arms, .. } => {
                    for arm in arms {
                        for st in &arm.body {
                            walk(st, lets, assigned);
                        }
                    }
                }
                _ => {}
            }
            // Runtime `match`/block expressions carry statements in
            // `Expr::Block`; the statement walk above cannot see assignments
            // inside them. Scan expression blocks recursively so a reassigned
            // local is pre-declared in the entry block instead of being
            // alloca'd inside a match arm (LLVM dominance failure).
            crate::ast::visit::walk_stmts(std::slice::from_ref(s), &mut |expr| {
                if let Expr::Block(body) = expr {
                    for st in body {
                        walk(st, lets, assigned);
                    }
                }
            });
        }
        let mut lets: HashMap<String, Option<Type>> = HashMap::new();
        let mut assigned: HashSet<String> = HashSet::new();
        for s in stmts {
            walk(s, &mut lets, &mut assigned);
        }
        // 2026-10-22: lazy RHS blocks can mutate locals without executing on
        // every edge. Discover expression-carried statement bodies through
        // the exhaustive visitor too; otherwise codegen keeps the RHS's SSA
        // assignment even on the skipped edge. Existing statement coverage
        // and sorted entry-slot emission remain unchanged.
        crate::ast::visit::walk_stmts(stmts, &mut |expression| {
            if let Expr::Block(body) = expression {
                for statement in body {
                    walk(statement, &mut lets, &mut assigned);
                }
            }
        });
        let out: HashMap<String, Option<Type>> = lets
            .into_iter()
            .filter(|(n, _)| assigned.contains(n))
            .collect();
        // 2026-11-18 (D1 investigation): name what the caller will pre-declare, and
        // with which declared type. Without this, a local whose slot ends up typed
        // from its INITIALISER looks identical to one that was never collected, and
        // two fix attempts went to the wrong layer because of it.
        if std::env::var_os("BRIEV_DBG_REASSIGNED").is_some() {
            let mut names: Vec<String> = out
                .iter()
                .map(|(k, v)| {
                    format!(
                        "{k}:{}",
                        v.as_ref()
                            .map(|t| format!("{t:?}"))
                            .unwrap_or_else(|| "<no declared type>".into())
                    )
                })
                .collect();
            names.sort();
            eprintln!("[reassigned] {}", names.join(", "));
        }
        out
    }

    /// 2026-12-04 (issue #194 regression): locals of an INLINE struct type
    /// (a plain `struct`, not a collection, obj, or enum) that are mutated
    /// only through projections (`o.x = …`, `o.a[0] = …`). Such a base must
    /// be pre-declared like a reassigned let so its bare `let o: T;` binds an
    /// entry slot; otherwise the first projection reads an uninitialised
    /// handle. Collections/objs are deliberately excluded — their slots carry
    /// the aggregate/ABI form, not the boxed-word handle.
    pub(crate) fn field_mutated_inline_struct_lets(
        &self,
        body: &[Statement],
    ) -> Vec<(String, Option<Type>)> {
        let mut declared: std::collections::HashMap<String, Option<Type>> =
            std::collections::HashMap::new();
        collect_declared_let_types(body, &mut declared);
        let mut bases: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
        collect_projection_bases(body, &mut bases);
        bases
            .into_iter()
            .filter_map(|name| {
                let ty = declared.get(&name).cloned().flatten()?;
                self.is_inline_struct_value_type(&ty)
                    .then_some((name, Some(ty)))
            })
            .collect()
    }

    /// True when `ty` is a plain inline `struct` value (boxed-word handle
    /// storage) — not a collection, obj, or enum, whose slots keep their own
    /// ABI form.
    fn is_inline_struct_value_type(&self, ty: &Type) -> bool {
        let base = match ty {
            Type::Custom(n) | Type::Applied(n, _) => n,
            _ => return false,
        };
        self.ctx.struct_types.contains_key(base)
            && !self.ctx.coll_storage.contains_key(base)
            && !self.ctx.obj_types.contains(base)
            && !self.is_enum_type_name(base)
    }

    /// Pre-declare entry-block allocas for every let in `body` that is
    /// reassigned inside a nested block, and bind them in `let_bindings` so
    /// the let handler (emit_stmt.rs) stores into the entry slot instead of
    /// demoting an alloca at the assignment site. Call AFTER clear_locals()
    /// (it wipes the binding maps) and BEFORE the body loop.
    ///
    /// 2026-10-16 (cpp-vs-briev P0, flaw 4): the reactive `@txn_<name>`
    /// emitters were a third emission path the two earlier fixes missed —
    /// emit_definition (2026-08-04, compiler-in-Briev) and the SSA main's
    /// cross-txn aggregation (2026-10-14, BUGS.md 9303) both pre-declare,
    /// but `@txn_parse_data` et al. demoted `let b = 0;` + `when c { b = …; }`
    /// into guard.thenN while the post-guard reads landed in guard.endN
    /// ("Instruction does not dominate all uses!" — clang rejects the module
    /// at every -O level; every Otto/Westerlund recommender program hit it).
    /// Centralizes the alloca-emission block that previously lived inline in
    /// emit_definition. Undo: delete this helper and restore the inline
    /// blocks at the three call sites.
    /// The shared body-emission prologue: the per-driver state resets, then
    /// the reassigned-let entry-alloca pre-declaration.
    ///
    /// 2026-10-16 (stability S4): flaw 4 happened because the reset+predeclare
    /// sequence was hand-rolled in every body-emission driver and two of them
    /// forgot the predeclare (guard-scoped allocas, non-dominating reads).
    /// One helper, every driver calls it — the omission class is dead. The
    /// `opts` reproduce each driver's historical reset set exactly; `###`
    /// -pinned corpus byte-identity is the gate. The SSA main's cross-txn
    /// aggregate (loop_engine/ssa.rs) is a DIFFERENT mechanism (one map over
    /// all txns) and stays explicit with a cross-reference. Undo: re-inline
    /// the sequences at the call sites.
    fn emit_body_prologue(
        &mut self,
        out: &mut String,
        body: &[Statement],
        opts: PrologueOpts,
        narrow: Option<(&[crate::hir::stmt::HirStmt], &[(String, Type)])>,
    ) {
        if opts.reset_ssa_caches {
            self.fun.ssa_old_int_regs.clear();
            self.fun.ssa_old_float_regs.clear();
        }
        if opts.clear_locals {
            self.fun.clear_locals();
        }
        if opts.reset_terminated {
            self.fun.terminated = false;
        }
        self.predeclare_reassigned_lets(out, body, narrow);
        self.allocate_sret_entry_slots(out, body);
        if opts.reset_callable_flag {
            self.fun.in_callable_txn = false;
        }
        if opts.reset_return_state {
            self.fun.returns_i64 = false;
            self.fun.fn_ret_ty = "void".to_string();
        }
    }

    fn predeclare_reassigned_lets(
        &mut self,
        out: &mut String,
        body: &[Statement],
        narrow: Option<(&[crate::hir::stmt::HirStmt], &[(String, Type)])>,
    ) {
        self.fun.reassigned_lets = Self::collect_reassigned_lets(body);
        // 2026-12-04 (issue #194 regression): a bare `let o: Struct;` mutated
        // only through projections (`o.x = …`, `o.a[0] = …`) is not a
        // top-level `Ident` assignment, so the collector above misses it and
        // no entry slot is pre-declared — the bare-let read then loads an
        // uninitialised handle. Add those inline-struct bases here (collections
        // and objs are excluded: their slots use the aggregate/ABI form).
        for (name, ty) in self.field_mutated_inline_struct_lets(body) {
            self.fun.reassigned_lets.entry(name).or_insert(ty);
        }
        // Sorted by name: reassigned_lets is a HashMap, and unsorted
        // iteration assigns the entry-alloca register numbers in per-process
        // random order (house rule §4 — the .ll drift BUGS.md 9303 fixed for
        // the sa-slots). The pre-2026-10-16 emit_definition block had the
        // same latent nondeterminism.
        let mut reassigned: Vec<(String, Option<Type>)> = self
            .fun
            .reassigned_lets
            .iter()
            .map(|(n, t)| (n.clone(), t.clone()))
            .collect();
        reassigned.sort_by(|a, b| a.0.cmp(&b.0));
        // 2026-12-26 (PE-5 C3): one HIR scan proves which private scalar
        // local slots can narrow; every other slot keeps the original width.
        let scan = narrow.map(|(hir, params)| super::width_narrow::BodyScan::new(hir, params));
        for (name, ty) in &reassigned {
            let width = scan
                .as_ref()
                .and_then(|scan| self.private_slot_width(name, ty.as_ref(), scan));
            self.declare_reassigned_slot(out, "  ", name, ty.as_ref(), width);
        }
    }

    /// 2026-11-23 (#152): pre-declare the reassigned locals of an INLINED
    /// member body in the block the body starts in.
    ///
    /// `predeclare_reassigned_lets` reads the AST body of the function being
    /// emitted. A collection member body (`HashMap.get`, `List.push`, …) is
    /// inlined at the CALL site and its statements are never part of that AST,
    /// so a local it declares and reassigns (`let r: V = 0 as V;` … `r =
    /// vals[p];` inside a `when`) was unknown to it. The mutation then demoted
    /// `r` at the assignment site: the `alloca` and its seed store landed
    /// inside the guard block while the read sat after the enclosing loop, so
    /// the slot was both out of dominance and unseeded on every path that
    /// skipped the guard ("Instruction does not dominate all uses!").
    ///
    /// Declaring the slot before the inlined body's first statement seeds it
    /// at the declaration point and dominates every read, exactly like a
    /// function-local reassigned `let`. Names already bound (the caller's
    /// params, a shadowed local) are left alone. Undo: drop the call in
    /// `emit_member_body` — the lazy assignment-site demotion returns.
    pub(super) fn predeclare_inline_reassigned_lets(
        &mut self,
        out: &mut String,
        body: &[Statement],
        indent: &str,
    ) {
        let found = Self::collect_reassigned_lets(body);
        // 2026-12-04 (issue #194 regression): also cover locals mutated only
        // through projections of an inline struct (see the top-level path).
        let mut merged = found;
        for (name, ty) in self.field_mutated_inline_struct_lets(body) {
            merged.entry(name).or_insert(ty);
        }
        // Sorted by name: same determinism rule as the entry-block path.
        let mut names: Vec<(String, Option<Type>)> = merged.into_iter().collect();
        names.sort_by(|a, b| a.0.cmp(&b.0));
        for (name, ty) in &names {
            if self.fun.let_bindings.contains_key(name) {
                continue;
            }
            self.declare_reassigned_slot(out, indent, name, ty.as_ref(), None);
            self.fun.reassigned_lets.insert(name.clone(), ty.clone());
        }
    }

    /// Emit one pre-declared local slot and register it as an alloca binding.
    pub(super) fn declare_reassigned_slot(
        &mut self,
        out: &mut String,
        indent: &str,
        name: &str,
        ty: Option<&Type>,
        narrow: Option<super::width_narrow::SlotWidth>,
    ) {
        let slot = self.fun.gen_reg();
        // 2026-12-01 (issue #194): a slot holds the VALUE's SSA form, so an
        // inline aggregate's slot is the boxed-word HANDLE, not `llvm_type`'s
        // `ptr` spelling (which is the FFI ABI, not the stored form).
        let original_slot_ty = ty
            .map(|t| self.value_slot_llvm_type(t))
            .unwrap_or_else(|| "i64".to_string());
        let slot_ty = narrow
            .map(|width| width.llvm().to_string())
            .unwrap_or(original_slot_ty);
        if self.fun.defer_struct_allocas {
            self.fun
                .pending_struct_allocas
                .push(format!("  {slot} = alloca {slot_ty}, align 8"));
        } else {
            writeln!(out, "{}{} = alloca {}, align 8", indent, slot, slot_ty).ok();
        }
        if let Some(width) = narrow {
            // PE-5 C3: the width fact travels with this exact slot register.
            self.fun
                .narrowed_slots
                .insert(slot.clone(), width.llvm().to_string());
        }
        self.fun.let_bindings.insert(name.to_string(), slot.clone());
        self.fun.let_binding_allocas.insert(slot);
        self.fun
            .let_binding_types
            .insert(name.to_string(), ty.cloned().unwrap_or_else(Type::int));
        self.fun
            .let_original_types
            .insert(name.to_string(), ty.cloned().unwrap_or_else(Type::int));
    }

    /// Zero-init an aggregate slot (`ty` is an LLVM `[N x T]` / `{ ... }`
    /// string): `llvm.memset` at or above
    /// `config_tuning::ir_lowering().aggregate_zero_init_memset_bytes`, the
    /// plain `store <ty> zeroinitializer` below it (byte-identical to the
    /// pre-2026-10-16 emission).
    ///
    /// 2026-10-16 (cpp-vs-briev P1, flaw 1): a 1.6M-element global array
    /// lowered to one multi-megabyte aggregate store that crashed LLVM 17's
    /// X86 instruction selector (Otto Westerlund's `probe_bigarray`;
    /// ENVIRONMENT-DEPENDENT — clang 23 handles it) and is pathological at
    /// any version. The memset intrinsic is declared unconditionally in the
    /// module prelude. `llvm_struct_size` is a byte-accurate size for the
    /// types this site sees; on a parse miss we keep the old store (no
    /// speculative memset of a wrong length). Undo: point both call sites
    /// back at the `store … zeroinitializer` write.
    pub(super) fn emit_aggregate_zero_init(
        &mut self,
        out: &mut String,
        indent: &str,
        ty: &str,
        gep: &str,
    ) {
        let threshold = crate::config_tuning::ir_lowering().aggregate_zero_init_memset_bytes;
        match llvm_aggregate_byte_size(ty) {
            Some(bytes) if bytes as usize >= threshold => {
                writeln!(
                    out,
                    "{}call void @llvm.memset.p0.i64(ptr {}, i8 0, i64 {}, i1 false)",
                    indent, gep, bytes
                )
                .ok();
            }
            _ => {
                writeln!(
                    out,
                    "{}store {} zeroinitializer, ptr {}, align {}",
                    indent,
                    ty,
                    gep,
                    self.align_of(ty)
                )
                .ok();
            }
        }
    }
    /// Check if any modifier has the given name and extract its export name.
    /// Returns Some(export_name) if #export or #export("name") was found.
    /// 2026-07-14: string_value() removed from Annotation. Extract from tag.value instead.
    pub fn get_export_name(modifiers: &[crate::ast::Annotation]) -> Option<String> {
        for tag in modifiers {
            if tag.name == "export" {
                let export_name = tag
                    .value
                    .as_ref()
                    .and_then(|v| {
                        if let Expr::Quoted(bytes) = v {
                            Some(String::from_utf8_lossy(bytes).to_string())
                        } else {
                            None
                        }
                    })
                    .unwrap_or_else(|| tag.name.clone());
                if export_name == "export" {
                    return None;
                }
                return Some(export_name);
            }
        }
        None
    }

    /// Emit cleanup calls for all local variables whose type has an
    /// OnExit foreign destructor. Called at scope exit points.
    fn emit_on_exit_cleanup(&mut self, out: &mut String, indent: &str) {
        let Some(ref universe) = self.ctx.type_universe else {
            return;
        };
        for (name, ty) in &self.fun.let_binding_types {
            let type_name = match ty {
                crate::ast::Type::Custom(n) => n,
                crate::ast::Type::Applied(n, _) => n,
                _ => continue,
            };
            let Some(resolved) = universe.types.get(type_name) else {
                continue;
            };
            // 2026-07-14: on_exit removed from ResolvedType, check properties["on_exit"] instead.
            let on_exit_fn = resolved.properties.get("on_exit").and_then(|pv| {
                if let crate::ast::PropertyValue::Identifier(s) = pv {
                    Some(s.clone())
                } else {
                    None
                }
            });
            let Some(ref on_exit_fn) = on_exit_fn else {
                continue;
            };
            let Some(reg) = self.fun.let_bindings.get(name) else {
                continue;
            };
            // Emit: call void @on_exit_fn(i64 %reg)
            writeln!(
                out,
                "{}{} = call i64 @{}(i64 {})",
                indent,
                format!("%pcl{}", self.fun.txn_counter),
                on_exit_fn,
                reg
            )
            .ok();
            self.fun.txn_counter += 1;
        }
    }

    /// 2026-08-09 (Phase 10): emit all registered `defer` bodies LIFO and
    /// clear the stack. Called before every exit of a transaction/reactive
    /// firing (term, rollback, fallthrough ret). A defer body may itself
    /// register more defers — they are collected and flushed too (each runs
    /// exactly once).
    pub(super) fn flush_defer_cleanup(&mut self, out: &mut String, indent: &str) {
        while let Some(body) = self.fun.defer_bodies.pop() {
            // 2026-11-12 (H5 phase C): children emit through the pair walk —
            // native-first, splicing the SOURCE child for a declining native
            // arm (no statement reconstruction at flush time).
            let _ = super::emit_hir_stmt::emit_children_pair(
                self,
                out,
                &body.hir,
                &body.ast,
                super::emit_hir_stmt::ChildPairWalk {
                    indent,
                    break_on_terminated: false,
                    thread_last: false,
                },
            );
        }
    }

    /// 2026-08-18 (Phase C, BUGS.md member-field arrow): the base type name of
    /// a collection identifier — a function local, a state field, or a BARE
    /// member name in a pooled member body (the field slot is `{prefix}.{name}`
    /// like `PiggyBank.items`, never the bare name). A pooled slot's briev type
    /// is the COLUMN type `Vector(inner, [Anonymous(1)])` (e.g. `List<Int>[1]`)
    /// — peel the Vector wrapper before extracting the base. Shared by the
    /// strategy dispatchers (insert/extract) so the member-field arrow finds
    /// its InsertAt/ExtractFrom binding; without it the push was a no-op.
    pub(super) fn collection_base_type_name(&self, var_name: &str) -> Option<String> {
        fn base_name(ty: &crate::ast::Type) -> Option<String> {
            peel_column_type(ty).map(|(b, _)| b)
        }
        if let Some(ty) = self.fun.let_original_types.get(var_name) {
            return base_name(ty);
        }
        if let Some(&idx) = self.ctx.field_index_map.get(var_name) {
            let ty = self.ctx.field_briev_types.get(idx)?;
            return base_name(ty);
        }
        if let Some((prefix, _)) = &self.fun.self_prefix {
            let slot = format!("{}.{}", prefix, var_name);
            if let Some(&idx) = self.ctx.field_index_map.get(&slot) {
                let ty = self.ctx.field_briev_types.get(idx)?;
                return base_name(ty);
            }
        }
        // 2026-08-18 (Phase D, PiggyBank): a POOLED INSTANCE identifier
        // (`all ~<- piggy`, `piggy <- 1`) has no top-level slot — resolve the
        // instance prefix's base so the strategy dispatchers find its
        // ExtractFrom/InsertAt bindings.
        if let Some(ty) = self.resolve_id_type(var_name) {
            return base_name(&ty);
        }
        None
    }

    /// Check the target expression for an InsertAt strategy by looking up
    /// the variable's type in the TypeUniverse.
    fn lookup_strategy_type_name(&self, var_name: &str) -> Option<String> {
        self.collection_base_type_name(var_name)
    }

    pub(super) fn find_insert_strategy(
        &self,
        target: &crate::ast::Expr,
    ) -> Option<&crate::ast::top::OperatorDef> {
        // 2026-08-12 (slice 2 gap 3): peel AddrOf layers — the documented push
        // form `&items <- 3` lowers the target to AddrOf(Identifier(items));
        // without the peel the strategy lookup returned None and the push was
        // SILENTLY DROPPED (the arrow fell through to a plain assign).
        let mut t = target;
        while let crate::ast::Expr::AddrOf(inner) = t {
            t = inner;
        }
        self.find_insert_strategy_name(t.as_var_name()?)
    }

    /// 2026-11-09 (H5 seam refactor): name-based insert strategy for the HIR
    /// arrow path (the AST variant delegates here).
    pub(super) fn find_insert_strategy_name(
        &self,
        var_name: &str,
    ) -> Option<&crate::ast::top::OperatorDef> {
        let type_name = self.lookup_strategy_type_name(var_name)?;
        self.ctx
            .operator_defs
            .get(&type_name)?
            .iter()
            .find(|d| d.op == "InsertAt")
    }

    /// 2026-08-18 (Phase D): the declared type of an identifier, across locals,
    /// state fields, self-prefixed pooled slots, and pooled INSTANCES (whose
    /// base comes from `obj_instance_inits` — a top-level `let piggy:
    /// PiggyBank<Int> = 0` has no state slot). Used to type the arrow's VALUE
    /// without emitting it (an instance identifier emits as the scalar Int
    /// fallback, which would defeat the insert/extract gate).
    pub(super) fn resolve_id_type(&self, name: &str) -> Option<crate::ast::Type> {
        self.fun
            .let_original_types
            .get(name)
            .cloned()
            .or_else(|| self.fun.let_binding_types.get(name).cloned())
            .or_else(|| {
                let &idx = self.ctx.field_index_map.get(name)?;
                self.ctx.field_briev_types.get(idx).cloned()
            })
            .or_else(|| {
                let (prefix, _) = self.fun.self_prefix.as_ref()?;
                let slot = format!("{}.{}", prefix, name);
                let &idx = self.ctx.field_index_map.get(&slot)?;
                self.ctx.field_briev_types.get(idx).cloned()
            })
            .or_else(|| {
                let (prefix, _row) = self.unpacked_instance_prefix(name)?;
                self.ctx
                    .obj_instance_inits
                    .get(&prefix)
                    .and_then(|(base, _)| {
                        self.ctx
                            .obj_type_params
                            .get(base)
                            .map(|_| crate::ast::Type::Custom(base.clone()))
                    })
                    .or_else(|| Some(crate::ast::Type::Custom(prefix)))
            })
    }

    /// 2026-08-18 (Phase D, PiggyBank): the element type of a target's
    /// `InsertAt` op — mirrors the typechecker's `push_element_type`. The arrow
    /// codegen must compare the value's type against this BEFORE emitting the
    /// push: `all ~<- piggy` (target `all: List<Int>`, value a PiggyBank) must
    /// NOT push — the typechecker already chose the EXTRACT (smash) path, and
    /// an unconditional push would insert the jar handle as an i64.
    pub(super) fn insert_element_type(
        &self,
        target: &crate::ast::Expr,
    ) -> Option<crate::ast::Type> {
        use crate::ast::TopLevel;
        let mut t = target;
        while let crate::ast::Expr::AddrOf(inner) = t {
            t = inner;
        }
        self.insert_element_type_name(t.as_var_name()?)
    }

    /// 2026-11-09 (H5 seam refactor): name-based element type for the HIR
    /// arrow path (the AST variant delegates here).
    pub(super) fn insert_element_type_name(&self, name: &str) -> Option<crate::ast::Type> {
        let full_ty = self.resolve_id_type(name)?;
        self.insert_element_type_for(&full_ty)
    }

    /// Resolve the insertion operand from a declared collection type, also
    /// before a literal has a binding name (2026-11-19 contextual literals).
    fn insert_element_type_for(&self, full_ty: &Type) -> Option<Type> {
        let (base, args) = match full_ty {
            crate::ast::Type::Custom(n) => (n.clone(), Vec::new()),
            crate::ast::Type::Applied(n, a) => (n.clone(), a.clone()),
            _ => return None,
        };
        let members = self.ctx.obj_members.get(&base)?;
        let params = self
            .ctx
            .obj_type_params
            .get(&base)
            .cloned()
            .unwrap_or_default();
        let subst: std::collections::HashMap<String, crate::ast::Type> =
            params.into_iter().zip(args.into_iter()).collect();
        // op-as-member `op InsertAt(v: T) { … }` — first param is the element.
        let member = members
            .iter()
            .find_map(|m| match m {
                TopLevel::TypeDefOperator(d) if d.name == "InsertAt" => {
                    d.parameters.first().map(|(_, ty)| ty.clone())
                }
                _ => None,
            })
            .or_else(|| {
                // Binding `op InsertAt: push(#Lh, #Rh)` → the impl member's param.
                let binding = self
                    .ctx
                    .operator_defs
                    .get(&base)?
                    .iter()
                    .find(|d| d.op == "InsertAt")?;
                let fn_name = match binding.impl_args.as_ref()? {
                    crate::ast::PropertyValue::Identifier(s) => s.clone(),
                    crate::ast::PropertyValue::List(items) => match items.first() {
                        Some(crate::ast::PropertyValue::Identifier(f)) => f.clone(),
                        _ => return None,
                    },
                    _ => return None,
                };
                let m = members
                    .iter()
                    .find(|m| crate::backend::llvm::emit_expr::member_briev_name(m) == fn_name)?;
                let params = match m {
                    TopLevel::Definition(d) => &d.parameters,
                    TopLevel::Transaction(t) => &t.parameters,
                    TopLevel::TypeDefOperator(d) => &d.parameters,
                    _ => return None,
                };
                params.first().map(|(_, ty)| ty.clone())
            })?;
        Some(crate::typechecker::substitute_type(&member, &subst))
    }

    /// 2026-12-20 (#327): classify a concrete Briev iterable type through
    /// the collection's declared operator surface (`op Count` + `op At`).
    /// Foreach calls this with the type of an ALREADY-EMITTED register when
    /// the receiver is not one of the statically nameable forms; the emitted
    /// type is authoritative, so nested field chains and call/index results
    /// all reach the same collection path without a syntax-specific matcher.
    pub(super) fn tier2_op_collection_type(
        &self,
        full_ty: &crate::ast::Type,
    ) -> Option<(crate::ast::Type, String)> {
        use crate::ast::TopLevel;
        let (base, args) = peel_column_type(full_ty)?;
        let members = self.ctx.obj_members.get(&base)?;
        let has_count = members
            .iter()
            .any(|m| matches!(m, TopLevel::TypeDefOperator(d) if d.name == "Count"));
        let has_at = members
            .iter()
            .any(|m| matches!(m, TopLevel::TypeDefOperator(d) if d.name == "At"));
        if !(has_count && has_at) {
            return None;
        }
        let at = members.iter().find_map(|m| match m {
            TopLevel::TypeDefOperator(d) if d.name == "At" => Some(d),
            _ => None,
        })?;
        let raw_elem = at
            .output_type
            .as_ref()
            .and_then(|o| o.all_types().into_iter().next())
            .unwrap_or_else(crate::ast::Type::int);
        let params = self
            .ctx
            .obj_type_params
            .get(&base)
            .cloned()
            .unwrap_or_default();
        let subst: std::collections::HashMap<String, crate::ast::Type> =
            params.into_iter().zip(args.into_iter()).collect();
        let element_ty = crate::typechecker::substitute_type(&raw_elem, &subst);
        Some((element_ty, base))
    }

    /// 2026-08-12 (Iterable protocol, Tier 2, SPEC §11.4): does the list
    /// expression name a value whose type exposes `op Count` + `op At` as
    /// op-as-member operators? If so, returns `(element type, base name)` —
    /// the element type is the At member's return with the concrete generic
    /// args substituted (`List<String>` At → `T` → `String`). Structural
    /// iteration: the compiler knows only the operator surface, never a layout.
    pub(super) fn tier2_op_collection(
        &self,
        list: &crate::ast::Expr,
    ) -> Option<(crate::ast::Type, String)> {
        // 2026-08-18: the iterated expression is either a bare name (`items`,
        // a POOLED MEMBER slot `{prefix}.items`) or a FIELD ACCESS
        // (`ledger.items`) — both resolve through the column/slot type and are
        // peeled of the `Vector(inner, [Anonymous(1)])` column wrapper.
        // Previously only bare let/state names resolved and the foreach
        // panicked at emit_stmt.rs:262.
        let full_ty = match list {
            crate::ast::Expr::Identifier(name) => self.resolve_id_type(name)?,
            crate::ast::Expr::Field(recv, field) => {
                let recv_name = recv.as_var_name()?;
                let slot = format!("{}.{}", recv_name, field);
                if let Some(&idx) = self.ctx.field_index_map.get(&slot) {
                    self.ctx.field_briev_types.get(idx).cloned()?
                } else {
                    // A boxed/local receiver's member: the receiver type's
                    // struct field, substituted with the receiver's args.
                    let (base, args) = peel_column_type(&self.resolve_id_type(recv_name)?)?;
                    let fields = self.ctx.struct_types.get(&base)?;
                    let (_, fty) = fields.iter().find(|(n, _)| n == field)?;
                    let params = self
                        .ctx
                        .obj_type_params
                        .get(&base)
                        .cloned()
                        .unwrap_or_default();
                    let subst: std::collections::HashMap<String, crate::ast::Type> =
                        params.into_iter().zip(args.into_iter()).collect();
                    crate::typechecker::substitute_type(fty, &subst)
                }
            }
            _ => return None,
        };
        self.tier2_op_collection_type(&full_ty)
    }

    /// 2026-08-14 (Iterable protocol, slice-6 literal TYPES): does a Briev
    /// TYPE expose the Tier-2 `op Count`/`op At` surface? Used by call-site
    /// literal marshaling (`emit_user_call`): a `[1,2,3]` literal argument to
    /// a param declared `List<T>` constructs through the collection's OWN ops
    /// (`op Init`/`op InsertAt`) — never the stale `[len][elems]` heap-seq
    /// layout the members can't read. The layout tag lives in the type's
    /// member surface, not in a hardcoded name.
    pub(super) fn tier2_collection_type(&self, ty: &crate::ast::Type) -> bool {
        use crate::ast::TopLevel;
        let base = match ty {
            crate::ast::Type::Custom(n) | crate::ast::Type::Applied(n, _) => n.clone(),
            _ => return false,
        };
        let members = self.ctx.obj_members.get(&base);
        match members {
            Some(members) => {
                let has_count = members
                    .iter()
                    .any(|m| matches!(m, TopLevel::TypeDefOperator(d) if d.name == "Count"));
                let has_at = members
                    .iter()
                    .any(|m| matches!(m, TopLevel::TypeDefOperator(d) if d.name == "At"));
                has_count && has_at
            }
            None => false,
        }
    }

    /// 2026-12-20 (#327): cursor-collection classification from a concrete
    /// lowered type. Shares the emitted-register fallback with Tier 2.
    pub(super) fn tier1_cursor_collection_type(
        &self,
        full_ty: &crate::ast::Type,
    ) -> Option<(crate::ast::Type, String)> {
        use crate::ast::TopLevel;
        let (base, args) = peel_column_type(full_ty)?;
        let members = self.ctx.obj_members.get(&base)?;
        let has = |op: &str| {
            members
                .iter()
                .any(|m| matches!(m, TopLevel::TypeDefOperator(d) if d.name == op))
        };
        // Tier 1 requires the cursor ops; Tier 2 (Count/At) takes priority and
        // is handled by tier2_op_collection first.
        if !(has("Iter") && has("Step") && has("IsEnd") && has("Current")) {
            return None;
        }
        if has("Count") && has("At") {
            return None;
        }
        let current = members.iter().find_map(|m| match m {
            TopLevel::TypeDefOperator(d) if d.name == "Current" => Some(d),
            _ => None,
        })?;
        let raw_elem = current
            .output_type
            .as_ref()
            .and_then(|o| o.all_types().into_iter().next())
            .unwrap_or_else(crate::ast::Type::int);
        let params = self
            .ctx
            .obj_type_params
            .get(&base)
            .cloned()
            .unwrap_or_default();
        let subst: std::collections::HashMap<String, crate::ast::Type> =
            params.into_iter().zip(args.into_iter()).collect();
        let element_ty = crate::typechecker::substitute_type(&raw_elem, &subst);
        Some((element_ty, base))
    }

    /// 2026-08-12 (Iterable protocol): the FULL type of an identifier used as
    /// an iterable — a function local, a state field, or a POOLED instance
    /// (`let m = spawn HashMap(0)` — the identifier isn't a field, so its
    /// base comes from the instance mapping; the args are recovered from the
    /// monomorphized obj key when available).
    fn identifier_collection_type(&self, name: &str) -> Option<crate::ast::Type> {
        if let Some(ty) = self.fun.let_original_types.get(name) {
            return Some(ty.clone());
        }
        if let Some(&idx) = self.ctx.field_index_map.get(name) {
            return self.ctx.field_briev_types.get(idx).cloned();
        }
        if let Some((base, _)) = self.unpacked_instance_prefix(name) {
            // 2026-08-12: a POOLED instance (`let m = spawn HashMap(0)`)
            // unpacks into columns — the identifier isn't a field; the base
            // comes from the instance mapping. The concrete generic args are
            // recovered from the monomorphized member types at the member call
            // (emit_method_call resolves the mono key); the element-type
            // pre-derivation here uses the base only (a generic `V` element
            // type is refined to the concrete type by the Current member's
            // mono emission).
            return Some(crate::ast::Type::Custom(base));
        }
        None
    }

    /// 2026-08-12 (Iterable protocol, Tier 1, SPEC §11.4.1): does the list
    /// expression name a value whose type exposes `op Iter`/`op Step`/
    /// `op IsEnd`/`op Current` as op-as-member operators (and NOT Tier 2's
    /// Count/At)? If so, returns `(element type, base name)` — the element
    /// type is the Current member's return with the concrete args substituted.
    pub(super) fn tier1_cursor_collection(
        &self,
        list: &crate::ast::Expr,
    ) -> Option<(crate::ast::Type, String)> {
        let crate::ast::Expr::Identifier(name) = list else {
            return None;
        };
        let full_ty = self.identifier_collection_type(name)?;
        self.tier1_cursor_collection_type(&full_ty)
    }

    /// 2026-07-20: Find an OperatorDef for ExtractFrom by looking up the
    /// variable's type in the operator_defs map (populated from AST).
    /// Returns None when the type has no ExtractFrom operator definition.
    /// 2026-08-18 (Phase D): the value-side op of an arrow, selected by the
    /// arrow's CONSUME flag — `dest <- src` (read) prefers `CopyFrom`, the
    /// destructive `dest ~<- src` prefers `ExtractFrom`, the other is the
    /// fallback (mirrors the typechecker's extract_op_order). A PiggyBank's
    /// `all ~<- piggy` therefore finds `ExtractFrom` (smash), while `x <- piggy`
    /// resolves `CopyFrom` (the sealed read error — rejected in typechecking).
    pub(super) fn find_extract_strategy_for_arrow(
        &self,
        target: &crate::ast::Expr,
        consume: bool,
    ) -> Option<&crate::ast::top::OperatorDef> {
        let mut t = target;
        while let crate::ast::Expr::AddrOf(inner) = t {
            t = inner;
        }
        self.find_extract_strategy_for_arrow_name(t.as_var_name()?, consume)
    }

    /// 2026-11-09 (H5 seam refactor): name-based extract strategy for the HIR
    /// arrow path (the AST variant delegates here).
    pub(super) fn find_extract_strategy_for_arrow_name(
        &self,
        var_name: &str,
        consume: bool,
    ) -> Option<&crate::ast::top::OperatorDef> {
        let (first, second) = if consume {
            ("ExtractFrom", "CopyFrom")
        } else {
            ("CopyFrom", "ExtractFrom")
        };
        self.find_extract_strategy_op_name(var_name, first)
            .or_else(|| self.find_extract_strategy_op_name(var_name, second))
    }

    pub(super) fn find_extract_strategy(
        &self,
        target: &crate::ast::Expr,
    ) -> Option<&crate::ast::top::OperatorDef> {
        self.find_extract_strategy_op(target, "ExtractFrom")
    }

    fn find_extract_strategy_op(
        &self,
        target: &crate::ast::Expr,
        op: &str,
    ) -> Option<&crate::ast::top::OperatorDef> {
        // 2026-08-01 (A10): peel AddrOf layers — `<- &st` lowers to
        // Expression(AddrOf(AddrOf(Identifier))) and the plain `<- st` to
        // AddrOf(Identifier); the strategy lookup must reach the identifier.
        let mut t = target;
        while let crate::ast::Expr::AddrOf(inner) = t {
            t = inner;
        }
        self.find_extract_strategy_op_name(t.as_var_name()?, op)
    }

    /// 2026-11-09 (H5 seam refactor): name-based extract lookup shared by the
    /// AST and HIR arrow paths.
    fn find_extract_strategy_op_name(
        &self,
        var_name: &str,
        op: &str,
    ) -> Option<&crate::ast::top::OperatorDef> {
        let type_name = self.lookup_strategy_type_name(var_name)?;
        let def = self
            .ctx
            .operator_defs
            .get(&type_name)?
            .iter()
            .find(|d| d.op == op)?;
        // 2026-08-18 (Phase D): the arrow supplies NO arguments — a
        // parameterized member (the coll's CopyFrom `get(i)`) can never be the
        // target. Only a zero-param member reads/extracts.
        let fn_name = match def.impl_args.as_ref()? {
            crate::ast::PropertyValue::Identifier(s) => s.clone(),
            crate::ast::PropertyValue::List(items) => match items.first() {
                Some(crate::ast::PropertyValue::Identifier(f)) => f.clone(),
                _ => return None,
            },
            _ => return None,
        };
        let member = self
            .ctx
            .obj_members
            .get(&type_name)?
            .iter()
            .find(|m| crate::backend::llvm::emit_expr::member_briev_name(m) == fn_name)?;
        let params = match member {
            crate::ast::TopLevel::Definition(d) => &d.parameters,
            crate::ast::TopLevel::Transaction(t) => &t.parameters,
            crate::ast::TopLevel::TypeDefOperator(d) => &d.parameters,
            _ => return None,
        };
        if params.is_empty() { Some(def) } else { None }
    }

    pub(super) fn emit_header(&self, out: &mut String) {
        writeln!(out, "; ModuleID = 'program.ll'").ok();
        writeln!(out, "source_filename = \"program.bv\"").ok();
        // 2026-07-11: Phase 6 — target triple and data layout are now
        // configurable via CompilerContext.target_triple / .data_layout.
        if let Some(ref dl) = self.ctx.data_layout {
            writeln!(out, "target datalayout = \"{}\"", dl).ok();
        }
        writeln!(out, "target triple = \"{}\"", self.ctx.target_triple).ok();
        // 2026-09-13 (rv64 capability kernel): linker script path comment.
        // compile.rs reads `; linker: <path>` and passes -T<path> to the linker.
        if let Some(ref ld) = self.ctx.linker_script {
            writeln!(out, "; linker: {}", ld).ok();
        }
    }

    /// Emit LLVM struct type declarations for user-defined struct types.
    /// Each struct becomes a named LLVM type so foreign callers (Rust via LTO,
    /// Python via ctypes) can match the memory layout. All fields are boxed
    /// as i64 (Briev's universal scalar storage type).
    ///
    /// Called after `emit_header()` and before `emit_declares()` so that
    /// struct types are available for use in function signatures emitted
    /// later. Structs with no fields are emitted as `{}` (empty type).
    ///
    /// 2026-07-10: Phase 1 — zero-copy GLUE bridge struct type declarations.
    pub(super) fn declare_struct_types(&self, out: &mut String) {
        writeln!(out).ok();
        // 2026-07-30: Emit known struct types from the universe (String, SmallString64,
        // UTF8View, Slice, etc.) BEFORE user-defined struct types. These affect LLVM's
        // struct layout and alignment computation — without them, LICM/sinkRegion in
        // clang 18.1.3 crashes on loops that reference these types through FFI calls.
        // Also hardcode common stdlib types that may not have universe entries if the
        // importing benchmark doesn't reference them directly.
        //
        // 2026-08-01 (B4): the legacy struct-type declarations (SmallString64,
        // StaticString, UTF8View) were retired with their types — nothing
        // references them under the bits model (String is a bare String ptr).
        let mut emitted: std::collections::HashSet<String> = std::collections::HashSet::new();
        if let Some(u) = &self.ctx.type_universe {
            let mut universe_fields: Vec<(String, Vec<String>, bool, bool)> = Vec::new();
            for rt in u.types.values() {
                if rt.fields.is_empty() {
                    continue;
                }
                if emitted.contains(&rt.name) {
                    continue;
                }
                // 2026-08-13 (layout-keywords plan): `pack struct` emission.
                // Whole-byte packed (every field width % 8 == 0) uses LLVM's
                // native packed type `<{ ... }>` (no inter-element padding, GEP
                // works as usual). Sub-byte packed collapses to a byte array
                // `{ [N x i8] }` (N = storage bytes) with per-field bit-slices.
                let packed = self.ctx.packed_structs.contains(&rt.name);
                if packed {
                    // 2026-08-13: zero-width `Bits<0>` padding fields are
                    // filtered out of the aggregate (i0 is not a valid LLVM
                    // element type); they occupy no storage. Element types
                    // come from the packed authority (field_bits), so
                    // `Bits<48>` (Applied-form in source) emits i48, not the
                    // generic-application default i64.
                    let field_tys: Vec<String> = rt
                        .fields
                        .iter()
                        .filter(|(_, fty)| crate::type_universe::field_bits(fty, Some(u)) != 0)
                        .map(|(_, fty)| {
                            format!("i{}", crate::type_universe::field_bits(fty, Some(u)))
                        })
                        .collect();
                    let whole_byte =
                        crate::type_universe::is_whole_byte_packed(&rt.fields, Some(u));
                    universe_fields.push((rt.name.clone(), field_tys, true, whole_byte));
                    continue;
                }
                let field_tys: Vec<String> = rt
                    .fields
                    .iter()
                    .map(|(_, fty)| self.llvm_type(fty))
                    .collect();
                universe_fields.push((rt.name.clone(), field_tys, false, true));
            }
            universe_fields.sort_by_key(|(k, _, _, _)| k.clone());
            for (name, field_tys, packed, whole_byte) in &universe_fields {
                // 2026-12-02 (#198): a user struct named `State` collides
                // with the program-state type `%State` (emitted in
                // `declare_state_type`). Skip it here — the program-state
                // type wins.
                if name == "State" {
                    continue;
                }
                // 2026-08-13 (Phase 6): a union is a byte array of its largest
                // aligned field storage; fields overlay at offset 0.
                if self.ctx.unions.contains(name) {
                    let n = u.types.get(name).map(|r| r.bytes).unwrap_or(1).max(1);
                    writeln!(out, "%{} = type {{ [{} x i8] }}", name, n).ok();
                } else if *packed && !*whole_byte {
                    // Sub-byte packed: hide fields behind a byte array. N is the
                    // registered storage size (ceil(Σ bits / 8)).
                    let n = u.types.get(name).map(|r| r.bytes).unwrap_or(1);
                    writeln!(out, "%{} = type {{ [{} x i8] }}", name, n).ok();
                } else if *packed {
                    writeln!(out, "%{} = type <{{ {} }}>", name, field_tys.join(", ")).ok();
                } else {
                    writeln!(out, "%{} = type {{ {} }}", name, field_tys.join(", ")).ok();
                }
                emitted.insert(name.clone());
            }
        }
        if self.ctx.struct_types.is_empty() {
            return;
        }
        // Iteration order MUST be sorted by key for deterministic IR emission.
        let mut sorted: Vec<(String, Vec<(String, Type)>)> = self
            .ctx
            .struct_types
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        sorted.sort_by_key(|(k, _)| k.clone());
        for (name, fields) in &sorted {
            // 2026-07-31: skip if the universe already declared this type.
            if emitted.contains(name.as_str()) {
                continue;
            }
            // 2026-12-02 (#198): a user struct named `State` collides with
            // the compiler-generated program-state type `%State` (emitted in
            // `declare_state_type`). The program-state type wins — the user
            // struct's declaration is skipped (its layout is still computed
            // for field access, but no `%State` type is emitted for it).
            if name == "State" {
                continue;
            }
            // 2026-08-28 (Phase 3): mono keys ("Stack<Int, 8>") are not valid
            // LLVM identifiers — mangle non-identifier chars. Nothing
            // references the mono declaration by name (obj values are boxed
            // i64 handles, field access is i8-GEP by offset); the sanitized
            // declaration only keeps the type table complete and legal.
            let ident: String = name
                .chars()
                .map(|c| {
                    if c.is_ascii_alphanumeric() || c == '_' || c == '.' {
                        c
                    } else {
                        '.'
                    }
                })
                .collect();
            if fields.is_empty() {
                writeln!(out, "%{} = type {{}}", ident).ok();
            } else {
                // 2026-08-13: packed structs are always declared via the
                // universe path above; this path stays for plain structs.
                // 2026-08-16 (Phase 3a): field types go through llvm_type so
                // a fixed `T[N]` member declares `[N x i64]`, not the scalar
                // i64 collapse that misaligned inline-array coll structs.
                let field_tys: Vec<String> =
                    fields.iter().map(|(_, fty)| self.llvm_type(fty)).collect();
                writeln!(out, "%{} = type {{ {} }}", ident, field_tys.join(", ")).ok();
            }
        }
    }

    pub(super) fn emit_declares(&self, out: &mut String) {
        writeln!(out).ok();
        self.emit_trace_runtime_declares(out);
        writeln!(out, "declare void @llvm.assume(i1) #1").ok();
        writeln!(out, "declare void @llvm.trap() noreturn").ok();
        // 2026-09-11 (buffered stdout): NO declare — stdout_flush is a
        // Briev defn emitted in full in this module when present; a textual
        // declare duplicates it and LLVM rejects the redefinition. Bare
        // programs never call it (has_stdout_flush gate).
        // Intrinsic declares used by name#() instrinsic calls in emit_expr.
        // Previously these came from std/llvm.bv via as intrinsic, but the
        // name#() mechanism emits them directly without frgn_map entries.
        writeln!(out, "declare float @llvm.sqrt.f32(float) #1").ok();
        writeln!(out, "declare float @llvm.fabs.f32(float) #1").ok();
        writeln!(out, "declare float @llvm.ceil.f32(float) #1").ok();
        writeln!(out, "declare float @llvm.floor.f32(float) #1").ok();
        // 2026-06-29: Double-precision (Float64) intrinsic variants
        writeln!(out, "declare double @llvm.sqrt.f64(double) #1").ok();
        writeln!(out, "declare double @llvm.fabs.f64(double) #1").ok();
        writeln!(out, "declare double @llvm.ceil.f64(double) #1").ok();
        writeln!(out, "declare double @llvm.floor.f64(double) #1").ok();
        // 2026-12-05 (C-intrinsic tier W0): float-binary math has no integer
        // form; the lane is `emit_intrinsic_call`'s `is_float_math_binary`.
        // `Pow#` previously reached `emit_external_call` (undefined `@Pow`).
        writeln!(out, "declare float @llvm.pow.f32(float, float) #1").ok();
        writeln!(out, "declare double @llvm.pow.f64(double, double) #1").ok();
        writeln!(out, "declare i64 @llvm.ctpop.i64(i64) #1").ok();
        writeln!(out, "declare i64 @llvm.ctlz.i64(i64, i1) #1").ok();
        writeln!(out, "declare i64 @llvm.cttz.i64(i64, i1) #1").ok();
        writeln!(out, "declare i64 @llvm.abs.i64(i64, i1) #1").ok();
        writeln!(out, "declare i64 @llvm.bitreverse.i64(i64) #1").ok();
        // 2026-12-05 (C-intrinsic tier W1): rotate (count defined modulo the
        // width) and byteswap (operand's own width). i32 variants are for
        // narrow-Int / Bit<32> operands; the emitter picks by resolved width.
        writeln!(out, "declare i32 @llvm.fshl.i32(i32, i32, i32) #1").ok();
        writeln!(out, "declare i64 @llvm.fshl.i64(i64, i64, i64) #1").ok();
        writeln!(out, "declare i32 @llvm.fshr.i32(i32, i32, i32) #1").ok();
        writeln!(out, "declare i64 @llvm.fshr.i64(i64, i64, i64) #1").ok();
        writeln!(out, "declare i16 @llvm.bswap.i16(i16) #1").ok();
        writeln!(out, "declare i32 @llvm.bswap.i32(i32) #1").ok();
        writeln!(out, "declare i64 @llvm.bswap.i64(i64) #1").ok();
        // 2026-12-05 (C-intrinsic tier W2): overflow-checked arithmetic — the
        // value form takes extractvalue 0, the predicate form extractvalue 1.
        // The intrinsic NAME embeds the operand width, so the declaration is
        // derived from the target (Rule 26) instead of listing i32 and i64
        // variants: a hardcoded pair is dead weight on one target and a silent
        // width guess on the other.
        {
            let w = format!("i{}", self.ctx.int_bits);
            for intr in ["sadd", "ssub", "smul"] {
                writeln!(
                    out,
                    "declare {{ {w}, i1 }} @llvm.{intr}.with.overflow.{w}({w}, {w}) #1"
                )
                .ok();
            }
        }
        // Saturating float→int. Plain fptosi is poison for NaN/out-of-range;
        // these are the total conversions (Rust's `as` semantics).
        writeln!(out, "declare i64 @llvm.fptosi.sat.i64.f32(float) #1").ok();
        writeln!(out, "declare i64 @llvm.fptosi.sat.i64.f64(double) #1").ok();
        writeln!(out, "declare i64 @llvm.fptoui.sat.i64.f32(float) #1").ok();
        writeln!(out, "declare i64 @llvm.fptoui.sat.i64.f64(double) #1").ok();
        // 2026-12-05 (C-intrinsic tier W3): the missing float semantics.
        // Rounding modes, logarithms, sign transfer, and IEEE classification.
        writeln!(out, "declare float @llvm.trunc.f32(float) #1").ok();
        writeln!(out, "declare double @llvm.trunc.f64(double) #1").ok();
        writeln!(out, "declare float @llvm.round.f32(float) #1").ok();
        writeln!(out, "declare double @llvm.round.f64(double) #1").ok();
        writeln!(out, "declare float @llvm.roundeven.f32(float) #1").ok();
        writeln!(out, "declare double @llvm.roundeven.f64(double) #1").ok();
        writeln!(out, "declare float @llvm.log.f32(float) #1").ok();
        writeln!(out, "declare double @llvm.log.f64(double) #1").ok();
        writeln!(out, "declare float @llvm.log2.f32(float) #1").ok();
        writeln!(out, "declare double @llvm.log2.f64(double) #1").ok();
        writeln!(out, "declare float @llvm.exp2.f32(float) #1").ok();
        writeln!(out, "declare double @llvm.exp2.f64(double) #1").ok();
        writeln!(out, "declare float @llvm.copysign.f32(float, float) #1").ok();
        writeln!(out, "declare double @llvm.copysign.f64(double, double) #1").ok();
        writeln!(out, "declare i1 @llvm.is.fpclass.f32(float, i32) #1").ok();
        writeln!(out, "declare i1 @llvm.is.fpclass.f64(double, i32) #1").ok();
        // libm-only float math: LangRef has no llvm.tanh / llvm.atan2, so these
        // are FLOAT-ABI library calls — the `f`-suffixed symbol for Float.
        writeln!(out, "declare float @tanhf(float) #1").ok();
        writeln!(out, "declare double @tanh(double) #1").ok();
        writeln!(out, "declare float @atan2f(float, float) #1").ok();
        writeln!(out, "declare double @atan2(double, double) #1").ok();
        // 2026-12-05 (C-intrinsic tier W4): overlap-safe move (an intrinsic) and
        // the C tri-state byte compare (a declared libc call — there is no
        // llvm.memcmp; TargetLibraryInfo expands it).
        writeln!(
            out,
            "declare void @llvm.memmove.p0.p0.i64(ptr, ptr, i64, i1) #1"
        )
        .ok();
        writeln!(out, "declare i32 @memcmp(ptr, ptr, i64) #1").ok();
        writeln!(
            out,
            "declare void @llvm.memcpy.p0.p0.i64(ptr, ptr, i64, i1) #1"
        )
        .ok();
        writeln!(out, "declare void @llvm.memset.p0.i64(ptr, i8, i64, i1) #1").ok();
        // Runtime support functions
        // (__thread_pool_init__ deleted with the pthread pool - Family H.)
        // 2026-07-01: Stores the current state snapshot pointer for worker threads.
        // Called by main before __barrier_release__ so async body functions receive
        // the correct state argument instead of a garbage pointer.
        // 2026-07-28: atol and getenv used by GetEnvInt# intrinsic.
        writeln!(out, "declare i64 @atol(ptr) nounwind").ok();
        writeln!(out, "declare ptr @getenv(ptr) nounwind").ok();
        writeln!(out, "declare noalias ptr @malloc(i64) nounwind").ok();
        writeln!(out, "declare void @free(ptr) nounwind").ok();
        // 2026-08-09 (Phase 12, SPEC §19.3): `feature::Available` — the
        // optional-frgn runtime availability check (briev_rt.c).
        writeln!(out, "declare i64 @briev_symbol_available(ptr)").ok();
        // 2026-08-01 (D2): garbage scheduling — scheduled frees route through
        // rt_free so a benchmark can assert frees == allocs. argmemonly:
        // the call only touches memory via its pointer arg, so a scheduled
        // free after a loop must not make LLVM treat the whole function's
        // memory as clobbered (without it, hash_ops' loop ran 23x slower —
        // LLVM could not promote the state slots to registers).
        if !self.ctx.defn_params.contains_key("rt_free") {
            writeln!(out, "declare void @__briev_free(ptr) nounwind argmemonly").ok();
        }
        // 2026-08-01 (D2): `Now#` — monotonic clock for the watchdog
        // `within N ms` deadline compare.
        // 2026-09-10 (Family I): declare-guarded — the pure-Briev defn takes
        // the hidden %state, so an unconditional () declare would conflict.
        if !self.ctx.defn_params.contains_key("rt_now_ns") {
            writeln!(out, "declare i64 @__briev_now() nounwind").ok();
        }
        // 2026-08-23 (process.bv revival): process/environment helpers.
        writeln!(out, "declare i64 @__briev_spawn(ptr) nounwind").ok();
        writeln!(out, "declare ptr @__briev_spawn_output(ptr)").ok();
        writeln!(out, "declare i64 @__briev_setenv(ptr, ptr) nounwind").ok();
        if !self.ctx.defn_params.contains_key("rt_getcwd") {
            writeln!(out, "declare ptr @__briev_getcwd()").ok();
        }
        // 2026-11-20 (wave-6 W6-3): CLOCK_MONOTONIC ns — declare-guarded
        // like the Family-I helpers (a pure-Briev defn taking the hidden
        // %state pre-empts the C helper).
        if !self
            .ctx
            .defn_params
            .contains_key("briev_clock_monotonic_ns")
        {
            writeln!(out, "declare i64 @briev_clock_monotonic_ns() nounwind").ok();
        }
        if !self.ctx.defn_params.contains_key("rt_chdir") {
            writeln!(out, "declare i64 @__briev_chdir(ptr) nounwind").ok();
        }
        // getenv/strlen already declared at line ~638 (GetEnv# path).
        writeln!(out, "declare i64 @strlen(ptr)").ok();
        // 2026-06-26: realloc used by the arena allocator grow path when
        // the bump-allocated buffer is exhausted (emit_arena_alloc in mod.rs).
        writeln!(out, "declare ptr @realloc(ptr, i64) nounwind").ok();
        writeln!(out, "declare i64 @ShellCmd(i64)").ok();
        // 2026-07-26: ~50 dead declares removed — no Rust code path generated
        // calls to them. Only ShellCmd is kept (called via ShellCmd# intrinsic).
        // 2026-07-15: Raw OS syscall (SysCall# intrinsic)
        writeln!(
            out,
            "declare i64 @briev_syscall(i64, i64, i64, i64, i64, i64, i64)"
        )
        .ok();
        // 2026-07-15: Runtime system configuration (SysConf# intrinsic)
        writeln!(out, "declare i64 @briev_sysconf(i64)").ok();
        // 2026-07-15: Dynamic linker (DlOpen#/DlSym#/DlClose# intrinsics)
        writeln!(out, "declare ptr @dlopen(ptr, i32) nounwind").ok();
        writeln!(out, "declare ptr @dlsym(ptr, ptr) nounwind").ok();
        writeln!(out, "declare i32 @dlclose(ptr) nounwind").ok();
        // 2026-07-15: Stack backtrace (Backtrace# intrinsic)
        writeln!(out, "declare i64 @briev_backtrace()").ok();
        // 2026-07-15: POSIX socket/ioctl declarations removed — they conflict
        // with the defn wrappers in std/os/ (which now use SysCall# internally).
    }

    /// 2026-07-08: Fallback for types not in the universe (test code,
    /// custom types before registration).
    /// 2026-07-19: Fixed Float→"float" vs Float64→"double" mapping.
    /// The normalizer handles all properly registered types via category
    /// inference + config lookup; this is a last-resort fallback.
    fn fallback_llvm_type(ty: &Type) -> &'static str {
        match ty {
            Type::Ptr(_) => "ptr",
            Type::Void => "void",
            // 2026-08-13 (layout-keywords plan): Bits stores bits; the match
            // arms below are already bit widths, so the byte-era `* 8` is gone.
            Type::Bits(bits) => match bits {
                1 => "i1",
                8 => "i8",
                16 => "i16",
                32 => "i32",
                64 => "i64",
                _ => "i64",
            },
            _ => "i64",
        }
    }

    /// 2026-10-06 (wasm32 pointer width): the integer type for pointer↔integer
    /// conversions and pointer-sized arithmetic. Derived from `int_bits` (the
    /// data-layout pointer width — i32 on wasm32, i64 on native). NOT for
    /// ABI-fixed 64-bit values (String `[len]` headers, f64 bit patterns,
    /// Bits<64>), which stay i64.
    pub(super) fn ptr_int_ty(&self) -> String {
        format!("i{}", self.ctx.int_bits)
    }

    /// 2026-10-23 (tail-loop lowering): whether a parameter can live in one
    /// i64 loop slot with the exact representation already used by its body.
    /// Native floats and sub-i64 scalars are deferred; their header reload
    /// needs a typed cache alongside the existing float parameter cache.
    pub(super) fn tail_loop_i64_binding(&self, ty: &Type) -> bool {
        // Boxed Float keeps a native register cache at parameter entry; the
        // loop header reload would need the same typed-cache rebuild, so keep
        // those recursive defns on the existing path for now.
        if self.is_protocol_member(ty, "Float") {
            return false;
        }
        let llvm_ty = self.llvm_type(ty);
        matches!(
            llvm_ty.as_str(),
            "i64" | "i32" | "i16" | "i8" | "i1" | "ptr"
        ) || self.is_boxed_type(ty)
    }

    /// Whether the parameter's entry binding is already an i64 value (a
    /// pointer parameter is ptrtoint'd, a boxed parameter is widened, an i64
    /// parameter is raw). Native sub-i64 parameters stay in their own width.
    pub(super) fn tail_loop_binding_is_i64(&self, ty: &Type) -> bool {
        matches!(self.llvm_type(ty).as_str(), "i64" | "ptr") || self.is_boxed_type(ty)
    }

    pub(super) fn tail_loop_enabled(&self, d: &crate::ast::Definition) -> bool {
        // 2026-10-23 (regression gate): plain tail recursion is already TCO'd
        // cheaply by LLVM. Lowering every recursive stdlib helper changed the
        // register/stack shape enough to regress ws_frame 1.45x. This first
        // slice is limited to loop-carried nested-enum state, the ownership
        // shape that needed the carrier ABI in the first place.
        //
        // 2026-10-27 (wasm stack/TCO): wasm32 has no TCO — a deep self-tail
        // recursion grows the wasm stack linearly and OOBs at ~1682 items on
        // the default 64 KiB stack. Native keeps the carrier-only gate to
        // preserve ws_frame performance; wasm32 lowers every eligible direct
        // self-tail-recursive defn to an explicit loop.
        let carrier_eligible = !self
            .ctx
            .generalized_destination_ownership
            .recursive_carrier_obligations(&d.name)
            .is_empty();
        let plain_wasm = self.ctx.int_bits == 32 && !d.parameters.is_empty();
        // 2026-11-16 (M2 tail-loop owned destruction): a defn whose loop
        // re-allocates an owned (String/List) parameter on every backedge MUST
        // be lowered on every target — the plain recursive form has no place to
        // release the previous iteration's value, so it leaks quadratically
        // with the recursion depth (BUGS.md 2026-11-16). The owned-storage pass
        // records exactly the defns it proved safe to release, so this admits a
        // narrow, evidence-carrying subset rather than every recursion (the
        // 2026-10-23 ws_frame regression came from lowering all of them).
        let owned_carrying = self.ctx.owned_tail_params.contains_key(&d.name);
        // 2026-12-05 (#223): an iteration region is only a region because the
        // loop scopes its frame per iteration — the lowering IS the
        // iteration-boundary consumer the recursion guard asks for.
        let iteration = self.ctx.iteration_regions.contains(&d.name);
        let barrier = self.ctx.barrier_loops.contains(&d.name);
        if !carrier_eligible && !plain_wasm && !owned_carrying && !iteration && !barrier {
            return false;
        }
        self.ctx.tail_loop.is_lowerable(&d.name)
            && d.parameters
                .iter()
                .all(|(_, ty)| self.tail_loop_i64_binding(ty))
    }

    pub(super) fn llvm_type(&self, ty: &Type) -> String {
        // 2026-08-22 (spec-conformance Phase 3b): a structural sum
        // (`Int | String`) is a TAGGED HANDLE — i64 pointing at a 16-byte
        // image `{ i64 tag, i64 payload }`. Members are boxed/unboxed at the
        // seams (call args, returns, lets, match dispatch); the handle form
        // keeps %State columns and the call ABI uniform. See wrap_union_value.
        if matches!(ty, Type::Union(_)) {
            return "i64".to_string();
        }
        // 2026-10-08 (stabilise-for-use T1, Phase 5c): a `dyn Trait` value is a
        // FAT POINTER — the LLVM struct `{ ptr data, ptr table }`.
        //   `data`  — a pointer to the concrete value's heap image (the payload
        //             the impl methods operate on; threaded as the Self arg).
        //   `table` — a pointer to the per-(trait, concrete) thunk table
        //             `@__dyn_<Trait>_<Concrete>` (one slot per required fn,
        //             trait-declaration order). Member calls load the slot by
        //             requirement index and indirect-call through it.
        // Parse/typecheck/coercion were already complete (Phase 5b); this is
        // the codegen the panic was guarding. See emit_dyn_thunk_tables + the
        // dyn arm in emit_method_call.
        if matches!(ty, Type::Dyn(_)) {
            return "{ ptr, ptr }".to_string();
        }
        // 2026-08-13 (Phase 6): `Bits<N>` (both AST forms) is exactly N bits —
        // resolve the Applied("Bits", [Number(N)]) alias here so a `Bits<32>`
        // struct field reads/writes i32, not the generic i64. The casting
        // graph's generic application path widened it.
        if let Some(n) = crate::type_universe::bits_width(ty) {
            return format!("i{}", n);
        }
        // 2026-08-16 (Phase 3a): a fixed `T[N]` field lowers to an LLVM array
        // `[N x i64]` — `coll struct Fixed { data: Int[4] }` must be
        // `%Fixed = type { [4 x i64] }`, NOT `{ i64 }`. Field GEPs index the
        // array; the old scalar collapse made the literal path misalign reads
        // by the [len] header. State-slot push_field_type already uses
        // vector_array_llvm_type; this makes struct DECLARATIONS agree.
        if matches!(ty, Type::Vector(_, _)) {
            if let Some(arr) = self.vector_array_llvm_type(ty) {
                return arr;
            }
            if let Type::Vector(inner, _) = ty {
                return self.llvm_type(inner);
            }
        }
        // 2026-07-15: Ptr<T> always maps to LLVM opaque pointer type.
        // Must be checked BEFORE the universe lookup because Ptr<T> has no
        // primitive property set (it's a compiler construct, not from bootstrap.bv).
        if matches!(ty, Type::Ptr(_)) {
            return "ptr".to_string();
        }
        // 2026-12-18 (#274): a Slice is a two-word fat pointer. It is a
        // compiler construct (not a universe lookup), so this must precede
        // the struct-shape path; every ABI boundary uses the same value form.
        if matches!(ty, Type::Slice { .. }) {
            return slice_llvm_type();
        }
        // 2026-08-03: a fn value (callback param / CallPtr# operand) is a
        // two-word code/env PAIR — `ptr` under opaque pointers points at the
        // pair, not at the code. Dispatch loads word 0 and passes the pair as
        // env; see emit_call_ptr (2026-11-14 fix, it used to call the pair).
        if matches!(ty, Type::Function(_, _)) {
            return "ptr".to_string();
        }
        // 2026-08-17 (tuple correctness, plan
        // 2026-08-17-hashmap-storage-tuple-correctness.md): a TUPLE VALUE is a
        // boxed i64 handle (emit_tuple's `[len, e0, e1, …]` heap block,
        // ptrtoint'd). The universe/casting-graph path resolved a tuple param
        // to the struct type `{ i64, i64 }`, but the CALL SITE passes the boxed
        // i64 handle — an ABI mismatch (`%arg0` defined `{i64,i64}` but used as
        // `inttoptr i64`). Map a Tuple to the boxed handle type, exactly like
        // obj values below.
        if matches!(ty, Type::Tuple(_)) {
            return format!("i{}", self.ctx.int_bits);
        }
        // 2026-07-30: Slice<T> always uses { ptr, i64 } (fat pointer). Must be
        // checked BEFORE the general struct_types check because Slice is also
        // registered as a struct type but should be passed by value.
        // 2026-08-01 (B4): UTF8View removed (legacy type retired).
        if let Type::Custom(name) = ty {
            if name == "Slice" {
                return slice_llvm_type();
            }
        }
        // 2026-07-10: Phase 1 — check for user-defined struct types first.
        // Struct types are passed by pointer at the FFI boundary, so return
        // "ptr" (LLVM opaque pointer). The named struct type is declared in
        // `declare_struct_types()` for the foreign caller's reference.
        if let Type::Custom(name) = ty {
            // 2026-08-13 (obj value ABI): an `obj` VALUE is a boxed handle
            // (i{int_bits}), NOT a pointer — state slots, struct literals, and
            // field access all use the handle form. Checked BEFORE the
            // struct_types "ptr" (which is the StaticStruct FFI-pointer ABI).
            if self.ctx.obj_types.contains(name) {
                return format!("i{}", self.ctx.int_bits);
            }
            // 2026-08-26 (Track B): an enum value is the boxed-image handle.
            if self.is_enum_type_name(name) {
                return format!("i{}", self.ctx.int_bits);
            }
            if self.ctx.struct_types.contains_key(name) {
                return "ptr".to_string();
            }
        }
        // 2026-08-13: the mono form of an applied obj (`List<Int>`) is a
        // boxed handle too — `llvm_type` maps the applied base through the
        // same obj registry.
        if let Type::Applied(name, _) = ty {
            if self.ctx.obj_types.contains(name) {
                return format!("i{}", self.ctx.int_bits);
            }
            // 2026-08-26 (Track B): an enum value is the boxed-image handle.
            if self.is_enum_type_name(name) {
                return format!("i{}", self.ctx.int_bits);
            }
        }
        // 2026-08-15 (coll plan §3.5): SVO List multi-slot struct type REMOVED
        // — feature_svo was never enabled in production.
        // (fall through to the normal llvm_type path)
        // 2026-07-22: Strings use ptr (opaque pointer) — a Briev String value
        // is a ptr to a length-prefixed [len][bytes] buffer (B0 bits model).
        // 2026-07-31: Phase 3 (§8.4-D7) — String/Blob membership instead
        // of the type-name match.
        // 2026-08-01 (B4): the SSO `{ i64, i64 }` branches were retired — a
        // String is never a fat pointer under the bits model.
        if self.is_protocol_member(ty, "String") || self.is_protocol_member(ty, "Blob") {
            return "ptr".to_string();
        }
        // 2026-07-30: Struct-like types derive LLVM type from field shapes.
        // This handles Slice<T> (fields: { Ptr<T>, Int } → { ptr, i64 }),
        // List<T>, and any future struct type without requiring llvm_type
        // metadata or primordial entries. Must come AFTER the SSO/SVO/String
        // special cases but BEFORE the casting graph resolution.
        if let Some(rt) = self
            .ctx
            .type_universe
            .as_ref()
            .and_then(|u| ty.universe_key().and_then(|k| u.get(k)))
        {
            if !rt.fields.is_empty() {
                let field_tys: Vec<String> = rt
                    .fields
                    .iter()
                    .map(|(_, fty)| self.llvm_type(fty))
                    .collect();
                return format!("{{ {} }}", field_tys.join(", "));
            }
        }
        // 2026-07-30: Casting graph resolves LLVM type from (protocol, metadata).
        // This replaces the old universe llvm_type property lookup.
        // Types without protocol membership fall through to fallback_llvm_type.
        if let Some(graph) = self.ctx.casting_graph.as_ref() {
            if let Some(universe) = self.ctx.type_universe.as_ref() {
                return graph.resolve_llvm_type(universe, ty, self.ctx.int_bits);
            }
        }
        Self::fallback_llvm_type(ty).to_string()
    }

    /// Is this a boxed primordial type — the set marshaled to i64 for %State
    /// storage? Bool/Char/String/Data are always boxed; the 32-bit Float is
    /// boxed via bitcast(float→i32→i64).
    ///
    /// 2026-07-31: Phase 3 (§8.4-D1) — protocol membership (is_protocol_member)
    /// replaces the box_op hardcoded type-name fallback. Float64 (Float with
    /// bytes 8) is deliberately EXCLUDED: the legacy box_op only boxed the
    /// 32-bit Float, and Float64 params pass through as native double.
    pub(super) fn is_boxed_type(&self, ty: &Type) -> bool {
        if self.is_protocol_member(ty, "Bool")
            || self.is_protocol_member(ty, "Char")
            || self.is_protocol_member(ty, "String")
            || self.is_protocol_member(ty, "Blob")
        {
            return true;
        }
        self.is_protocol_member(ty, "Float")
            && self
                .ctx
                .type_universe
                .as_ref()
                .and_then(|u| ty.universe_key().and_then(|k| u.get(k)))
                .map_or(false, |rt| rt.bytes <= 4)
    }

    /// Is this a boxed NON-float type (Bool/Char/String/Data)? These become
    /// `Type::int()` in let_binding_types because their %State slot is i64.
    /// Float is NOT included — float stays `Type::float()` and is handled by
    /// ensure_float_reg via the reg_float_cache.
    ///
    /// 2026-07-31: Phase 3 (§8.4-D1) — protocol membership instead of the
    /// hardcoded name set.
    pub(super) fn is_boxed_int_type(&self, ty: &Type) -> bool {
        self.is_protocol_member(ty, "Bool")
            || self.is_protocol_member(ty, "Char")
            || self.is_protocol_member(ty, "String")
            || self.is_protocol_member(ty, "Blob")
    }

    /// Box a value of a boxed type to its i64 representation.
    ///
    /// 2026-07-31: Phase 3 (§8.4-D1) — the per-protocol conversion replaces
    /// the box_op name match: Bool → zext i8, Char → zext i32, String/Data →
    /// ptrtoint, Float → bitcast(float→i32) + zext. `float_tmp` is a fresh
    /// register name for the Float bitcast.
    pub(super) fn emit_box_value_to_i64(
        &mut self,
        out: &mut String,
        indent: &str,
        ty: &Type,
        raw: &str,
        conv: &str,
        float_tmp: &str,
    ) {
        if self.is_protocol_member(ty, "Bool") {
            writeln!(out, "{}{} = zext i8 {} to i64", indent, conv, raw).ok();
        } else if self.is_protocol_member(ty, "Char") {
            writeln!(out, "{}{} = zext i32 {} to i64", indent, conv, raw).ok();
        } else if self.is_protocol_member(ty, "String") || self.is_protocol_member(ty, "Blob") {
            writeln!(out, "{}{} = ptrtoint ptr {} to i64", indent, conv, raw).ok();
        } else if self.is_protocol_member(ty, "Float") {
            // 2026-12-23: boxing writes an i64 word for any boxed float width.
            // Derive the source LLVM width from the type's own metadata
            // (Half/Float16 -> half), never assume binary32.
            match self.llvm_type(ty).as_str() {
                "double" => {
                    writeln!(out, "{}{} = bitcast double {} to i64", indent, conv, raw).ok();
                }
                "float" => {
                    writeln!(
                        out,
                        "{}{} = bitcast float {} to i32",
                        indent, float_tmp, raw
                    )
                    .ok();
                    writeln!(out, "{}{} = zext i32 {} to i64", indent, conv, float_tmp).ok();
                }
                "half" | "bfloat" => {
                    writeln!(
                        out,
                        "{}{} = bitcast {} {} to i16",
                        indent,
                        float_tmp,
                        self.llvm_type(ty),
                        raw
                    )
                    .ok();
                    writeln!(
                        out,
                        "{}{} = zext i16 {} to {BOXED_WORD}",
                        indent, conv, float_tmp
                    )
                    .ok();
                }
                _ => {
                    let ll = self.llvm_type(ty);
                    let bits = self.float_category_bits(ty).unwrap_or(32);
                    let spelling = Self::float_spelling(bits);
                    if ll == spelling {
                        writeln!(
                            out,
                            "{}{} = bitcast {} {} to {BOXED_WORD}",
                            indent, conv, spelling, raw
                        )
                        .ok();
                    }
                }
            }
        }
    }

    pub(super) fn ensure_float_reg(
        &mut self,
        out: &mut String,
        indent: &str,
        reg: &TypedRegister,
    ) -> String {
        // Check cache first — even float-typed registers may have their
        // native float counterpart cached (e.g. parameter marshaling boxes
        // float to i64 at function entry; the cache maps boxed→native).
        if let Some(cached) = self.fun.reg_float_cache.get(&reg.name) {
            return cached.clone();
        }
        // 2026-07-17: If the register is Float (32-bit) but the caller expects
        // double (e.g. Print# passes to printf which variadic-promotes float),
        // emit an fpext to double. All briev floats are represented as float
        // (32-bit), but C variadic functions receive double (64-bit).
        if reg.ty == Type::float() {
            let dbl = self.fun.gen_reg();
            writeln!(
                out,
                "{}{} = fpext float {} to double",
                indent, dbl, reg.name
            )
            .ok();
            self.fun
                .reg_float_cache
                .insert(reg.name.clone(), dbl.clone());
            return dbl;
        }
        // 2026-07-17: For float64 (double) and non-float types, return as-is.
        // The old code used a hardcoded is_native = true path that always
        // returned reg.name directly, bypassing native_float_or_box entirely.
        reg.name.clone()
    }

    /// Emit epoll-based initialization for built-in trigger sources.
    /// Creates an epoll fd, registers each built-in trigger's source fd,
    /// and stores the epfd in a synthetic state field.
    pub(super) fn emit_trg_init(&mut self, out: &mut String) {
        // Need at least one built-in trigger to emit setup
        let has_builtin = self.ctx.triggers.iter().any(|(_, trg)| {
            matches!(
                trg.address,
                crate::ast::LinkRef::Stdin
                    | crate::ast::LinkRef::Timer(_)
                    | crate::ast::LinkRef::Signal(_)
            )
        });
        if !has_builtin {
            return;
        }

        // Constants
        let epoin = 0x01u32; // EPOLLIN
        let epolet = 0x80000000u32; // EPOLLET
        let epoloneshot = 0x40000000u32; // EPOLLONESHOT
        let f_setfl = 4; // F_SETFL
        let o_nonblock = 0x800u32; // O_NONBLOCK
        let clo_monotonic = 1; // CLOCK_MONOTONIC
        let tfd_nonblock = 0x800; // TFD_NONBLOCK = O_NONBLOCK = 2048 on x86_64
        let sfd_nonblock = 0x800; // SFD_NONBLOCK = O_NONBLOCK = 2048 on x86_64
        let sig_block = 0; // SIG_BLOCK

        // epoll_create1(0)
        let epfd = format!("%epfd");
        writeln!(out, "  {} = call i32 @epoll_create1(i32 0)", epfd).ok();

        // Store epfd in epfd_field slot
        let sge = format!("%sge{}", self.fun.txn_counter);
        self.fun.txn_counter += 1;
        if let Some(epfd_idx) = self.ctx.field_index_map.get("__trg_epfd") {
            // 2026-07-20: Intentionally hand-rolled — stores i32 (not i64); centralized
            // emit_state_store_i64_by_idx only handles i64 stores.
            writeln!(
                out,
                "  {} = getelementptr inbounds %State, ptr %state, i32 0, i32 {}",
                sge, epfd_idx
            )
            .ok();
            writeln!(out, "  store i32 {}, ptr {}, align 4", epfd, sge).ok();
        }

        // Per-trigger setup
        for (name, trg) in &self.ctx.triggers {
            let bit = self.ctx.dep_graph.bit_index.get(name).copied().unwrap_or(0);
            match &trg.address {
                crate::ast::LinkRef::Stdin => {
                    // fcntl(0, F_SETFL, O_NONBLOCK)
                    writeln!(
                        out,
                        "  %fcntl_{} = call i32 @fcntl(i32 0, i32 {}, i32 {})",
                        name, f_setfl, o_nonblock
                    )
                    .ok();
                    // epoll_event struct on stack: { events: EPOLLIN, data: { u64: bit } }
                    let ev_slot = format!("%ev_{}", name);
                    writeln!(out, "  {} = alloca i8, i64 16, align 8", ev_slot).ok();
                    let ev_events = format!("%eve_{}", name);
                    writeln!(
                        out,
                        "  {} = getelementptr i8, ptr {}, i64 0",
                        ev_events, ev_slot
                    )
                    .ok();
                    let ev_events_i32 = format!("%evei_{}", name);
                    writeln!(
                        out,
                        "  {} = bitcast ptr {} to ptr",
                        ev_events_i32, ev_events
                    )
                    .ok();
                    writeln!(out, "  store i32 {}, ptr {}, align 4", epoin, ev_events_i32).ok();
                    let ev_data = format!("%evd_{}", name);
                    writeln!(
                        out,
                        "  {} = getelementptr i8, ptr {}, i64 8",
                        ev_data, ev_slot
                    )
                    .ok();
                    let ev_data_u64 = format!("%evdu_{}", name);
                    writeln!(out, "  {} = bitcast ptr {} to ptr", ev_data_u64, ev_data).ok();
                    writeln!(out, "  store i64 {}, ptr {}, align 8", bit, ev_data_u64).ok();
                    // epoll_ctl(epfd, EPOLL_CTL_ADD, 0, &ev)
                    let ctl = format!("%ectl_{}", name);
                    writeln!(
                        out,
                        "  {} = call i32 @epoll_ctl(i32 {}, i32 1, i32 0, ptr {})",
                        ctl, epfd, ev_slot
                    )
                    .ok();
                }
                crate::ast::LinkRef::Timer(hz) => {
                    // timerfd_create(CLOCK_MONOTONIC, TFD_NONBLOCK)
                    let tfd = format!("%tfd_{}", name);
                    writeln!(
                        out,
                        "  {} = call i32 @timerfd_create(i32 {}, i32 {})",
                        tfd, clo_monotonic, tfd_nonblock
                    )
                    .ok();
                    // timerfd_settime(tfd, 0, &its, null) — fires at Hz
                    let its_slot = format!("%its_{}", name);
                    writeln!(out, "  {} = alloca i8, i64 32, align 8", its_slot).ok();
                    // itimerspec.it_interval.tv_sec = 0
                    // itimerspec.it_interval.tv_nsec = 1_000_000_000 / hz
                    let interval_nsec = if *hz > 0 {
                        1_000_000_000u64 / *hz as u64
                    } else {
                        0
                    };
                    // itimerspec.it_value.tv_sec = 0
                    // itimerspec.it_value.tv_nsec = interval_nsec (fire immediately, then at interval)
                    let its_val_sec = format!("%its_vs_{}", name);
                    writeln!(
                        out,
                        "  {} = getelementptr i8, ptr {}, i64 0",
                        its_val_sec, its_slot
                    )
                    .ok();
                    let its_val_sec_i64 = format!("%itsvsi_{}", name);
                    writeln!(
                        out,
                        "  {} = bitcast ptr {} to ptr",
                        its_val_sec_i64, its_val_sec
                    )
                    .ok();
                    writeln!(out, "  store i64 0, ptr {}, align 8", its_val_sec_i64).ok();
                    let its_val_nsec = format!("%its_vn_{}", name);
                    writeln!(
                        out,
                        "  {} = getelementptr i8, ptr {}, i64 8",
                        its_val_nsec, its_slot
                    )
                    .ok();
                    let its_val_nsec_i64 = format!("%itsvni_{}", name);
                    writeln!(
                        out,
                        "  {} = bitcast ptr {} to ptr",
                        its_val_nsec_i64, its_val_nsec
                    )
                    .ok();
                    writeln!(
                        out,
                        "  store i64 {}, ptr {}, align 8",
                        interval_nsec, its_val_nsec_i64
                    )
                    .ok();
                    let its_int_sec = format!("%its_is_{}", name);
                    writeln!(
                        out,
                        "  {} = getelementptr i8, ptr {}, i64 16",
                        its_int_sec, its_slot
                    )
                    .ok();
                    let its_int_sec_i64 = format!("%itsisi_{}", name);
                    writeln!(
                        out,
                        "  {} = bitcast ptr {} to ptr",
                        its_int_sec_i64, its_int_sec
                    )
                    .ok();
                    writeln!(out, "  store i64 0, ptr {}, align 8", its_int_sec_i64).ok();
                    let its_int_nsec = format!("%its_in_{}", name);
                    writeln!(
                        out,
                        "  {} = getelementptr i8, ptr {}, i64 24",
                        its_int_nsec, its_slot
                    )
                    .ok();
                    let its_int_nsec_i64 = format!("%itsini_{}", name);
                    writeln!(
                        out,
                        "  {} = bitcast ptr {} to ptr",
                        its_int_nsec_i64, its_int_nsec
                    )
                    .ok();
                    writeln!(
                        out,
                        "  store i64 {}, ptr {}, align 8",
                        interval_nsec, its_int_nsec_i64
                    )
                    .ok();
                    writeln!(out, "  %tfd_settime_{} = call i32 @timerfd_settime(i32 {}, i32 0, ptr {}, ptr null)", name, tfd, its_slot).ok();
                    // epoll_ctl(epfd, EPOLL_CTL_ADD, tfd, &ev)
                    let ev_slot = format!("%ev_{}", name);
                    writeln!(out, "  {} = alloca i8, i64 16, align 8", ev_slot).ok();
                    let ev_events = format!("%eve_{}", name);
                    writeln!(
                        out,
                        "  {} = getelementptr i8, ptr {}, i64 0",
                        ev_events, ev_slot
                    )
                    .ok();
                    let ev_events_i32 = format!("%evei_{}", name);
                    writeln!(
                        out,
                        "  {} = bitcast ptr {} to ptr",
                        ev_events_i32, ev_events
                    )
                    .ok();
                    writeln!(out, "  store i32 {}, ptr {}, align 4", epoin, ev_events_i32).ok();
                    let ev_data = format!("%evd_{}", name);
                    writeln!(
                        out,
                        "  {} = getelementptr i8, ptr {}, i64 8",
                        ev_data, ev_slot
                    )
                    .ok();
                    let ev_data_u64 = format!("%evdu_{}", name);
                    writeln!(out, "  {} = bitcast ptr {} to ptr", ev_data_u64, ev_data).ok();
                    writeln!(out, "  store i64 {}, ptr {}, align 8", bit, ev_data_u64).ok();
                    writeln!(
                        out,
                        "  %ectl_{} = call i32 @epoll_ctl(i32 {}, i32 1, i32 {}, ptr {})",
                        name, epfd, tfd, ev_slot
                    )
                    .ok();
                }
                crate::ast::LinkRef::Signal(sig) => {
                    // sigemptyset(&mask)
                    let mask_slot = format!("%mask_{}", name);
                    writeln!(out, "  {} = alloca i8, i64 128, align 8", mask_slot).ok();
                    writeln!(
                        out,
                        "  %sigemptyset_{} = call i32 @sigemptyset(ptr {})",
                        name, mask_slot
                    )
                    .ok();
                    // sigaddset(&mask, SIG)
                    let sig_num = sig_number(sig);
                    writeln!(
                        out,
                        "  %sigadd_{} = call i32 @sigaddset(ptr {}, i32 {})",
                        name, mask_slot, sig_num
                    )
                    .ok();
                    // sigprocmask(SIG_BLOCK, &mask, null)
                    writeln!(
                        out,
                        "  %sigprocmask_{} = call i32 @sigprocmask(i32 {}, ptr {}, ptr null)",
                        name, sig_block, mask_slot
                    )
                    .ok();
                    // signalfd(-1, &mask, SFD_NONBLOCK)
                    let sfd = format!("%sfd_{}", name);
                    writeln!(
                        out,
                        "  {} = call i32 @signalfd(i32 -1, ptr {}, i32 {})",
                        sfd, mask_slot, sfd_nonblock
                    )
                    .ok();
                    // epoll_ctl(epfd, EPOLL_CTL_ADD, sfd, &ev)
                    let ev_slot = format!("%ev_{}", name);
                    writeln!(out, "  {} = alloca i8, i64 16, align 8", ev_slot).ok();
                    let ev_events = format!("%eve_{}", name);
                    writeln!(
                        out,
                        "  {} = getelementptr i8, ptr {}, i64 0",
                        ev_events, ev_slot
                    )
                    .ok();
                    let ev_events_i32 = format!("%evei_{}", name);
                    writeln!(
                        out,
                        "  {} = bitcast ptr {} to ptr",
                        ev_events_i32, ev_events
                    )
                    .ok();
                    writeln!(out, "  store i32 {}, ptr {}, align 4", epoin, ev_events_i32).ok();
                    let ev_data = format!("%evd_{}", name);
                    writeln!(
                        out,
                        "  {} = getelementptr i8, ptr {}, i64 8",
                        ev_data, ev_slot
                    )
                    .ok();
                    let ev_data_u64 = format!("%evdu_{}", name);
                    writeln!(out, "  {} = bitcast ptr {} to ptr", ev_data_u64, ev_data).ok();
                    writeln!(out, "  store i64 {}, ptr {}, align 8", bit, ev_data_u64).ok();
                    writeln!(
                        out,
                        "  %ectl_{} = call i32 @epoll_ctl(i32 {}, i32 1, i32 {}, ptr {})",
                        name, epfd, sfd, ev_slot
                    )
                    .ok();
                }
                _ => {} // Explicit(addr), Linked(sym) — handled by emit_trg_load in step()
            }
        }
    }

    /// Load an external trigger value (MMIO address or C global).
    /// Built-in triggers (@stdin#, @timer#, @signal#) are stored to state
    /// by the event loop — load from the state field.
    pub(super) fn emit_trg_load(
        &mut self,
        out: &mut String,
        indent: &str,
        dst: &str,
        address: &crate::ast::LinkRef,
        trg_ty: &Type,
    ) {
        match address {
            crate::ast::LinkRef::Explicit(addr) => {
                let store_ty = super::trg_llvm_storage_ty(trg_ty, self.ctx.type_universe.as_ref());
                let tr_counter = self.fun.txn_counter;
                self.fun.txn_counter += 1;
                let raw = format!("%tr{}", tr_counter);
                writeln!(
                    out,
                    "{}{} = load volatile {}, {}* inttoptr (i64 {} to {}*), align 1",
                    indent, raw, store_ty, store_ty, addr, store_ty
                )
                .ok();
                self.emit_trg_load_finish(out, indent, dst, raw, trg_ty);
            }
            crate::ast::LinkRef::Linked(sym) => {
                let store_ty = super::trg_llvm_storage_ty(trg_ty, self.ctx.type_universe.as_ref());
                let tr_counter = self.fun.txn_counter;
                self.fun.txn_counter += 1;
                let raw = format!("%tr{}", tr_counter);
                writeln!(
                    out,
                    "{}{} = load volatile {}, {}* @{}",
                    indent, raw, store_ty, store_ty, sym
                )
                .ok();
                self.emit_trg_load_finish(out, indent, dst, raw, trg_ty);
            }
            // 2026-07-15: @ *ptr dynamic trigger — emit the pointer expression,
            // then load volatile from the resulting pointer value.
            // When --error-unresolved-trg is set, emit a null check before the
            // load that branches to unreachable if the pointer is null.
            crate::ast::LinkRef::Deref(ptr_expr) => {
                let store_ty = super::trg_llvm_storage_ty(trg_ty, self.ctx.type_universe.as_ref());
                let tr_counter = self.fun.txn_counter;
                self.fun.txn_counter += 1;
                let raw = format!("%tr{}", tr_counter);
                let ptr_reg = self.emit_expr(out, ptr_expr, indent);
                if self.trg_unresolved_action == crate::backend::llvm::TrgUnresolvedAction::Error {
                    let err_bb = format!("trg_err_{}", tr_counter);
                    let ok_bb = format!("trg_ok_{}", tr_counter);
                    let null_check = format!("%nullchk_{}", tr_counter);
                    writeln!(
                        out,
                        "{}{} = icmp eq ptr {}, null",
                        indent, null_check, ptr_reg.name
                    )
                    .ok();
                    writeln!(
                        out,
                        "  br i1 {}, label %{}, label %{}",
                        null_check, err_bb, ok_bb
                    )
                    .ok();
                    writeln!(out, "{}:", err_bb).ok();
                    writeln!(out, "  call void @llvm.trap()").ok();
                    writeln!(out, "  unreachable").ok();
                    writeln!(out, "{}:", ok_bb).ok();
                }
                writeln!(
                    out,
                    "{}{} = load volatile {}, ptr {}, align 1",
                    indent, raw, store_ty, ptr_reg.name
                )
                .ok();
                self.emit_trg_load_finish(out, indent, dst, raw, trg_ty);
            }
            _ => {
                // Stdin, Timer, Signal — event loop stores values to state.
                // Emit add i64 0, 0 as zero default; callers with field access
                // patterns will have already loaded from state via Identifier -> field_index_map path.
                writeln!(
                    out,
                    "{}{} = add i64 0, 0 ; built-in trigger (loaded by event loop)",
                    indent, dst
                )
                .ok();
            }
        }
    }

    /// Finish loading a trigger value after the raw load: convert to native LLVM type.
    ///
    /// 2026-07-31: Phase 3 (§8.4-D7) — protocol-membership dispatch replaces
    /// the hardcoded type-name match.
    pub(super) fn emit_trg_load_finish(
        &mut self,
        out: &mut String,
        indent: &str,
        dst: &str,
        raw: String,
        trg_ty: &Type,
    ) {
        if self.is_protocol_member(trg_ty, "Bool") {
            writeln!(out, "{}{} = trunc i8 {} to i1", indent, dst, raw).ok();
        } else if self.is_protocol_member(trg_ty, "Int") || self.is_protocol_member(trg_ty, "UInt")
        {
            // 2026-11-28 (RC1): the copied register's spelling is its RECORD
            // — an arena-phi handle (`add i64 0, %aapi86`) copied verbatim
            // is an i64 value, and the consumer (Store#'s canonical_ptr)
            // then trusted a stale i32 type guess (arena_free_cast).
            self.harvest_emitted_widths(out);
            let w = self
                .fun
                .value_llvm_ty
                .get(&raw)
                .filter(|w| w.starts_with('i'))
                .cloned()
                .unwrap_or_else(|| "i64".to_string());
            writeln!(out, "{}{} = add {} 0, {}", indent, dst, w, raw).ok();
            self.fun.record_value_width(dst, &w);
        } else if self.is_protocol_member(trg_ty, "Float") {
            writeln!(out, "{}{} = add float 0.0, {}", indent, dst, raw).ok();
        } else if self.is_protocol_member(trg_ty, "Char") {
            writeln!(out, "{}{} = zext i32 {} to i64", indent, dst, raw).ok();
        } else if self.is_protocol_member(trg_ty, "String")
            || self.is_protocol_member(trg_ty, "Blob")
        {
            writeln!(out, "{}{} = bitcast ptr {} to ptr", indent, dst, raw).ok();
        } else {
            writeln!(out, "{}{} = add i64 0, {}", indent, dst, raw).ok();
        }
    }

    pub(super) fn align_of(&self, ty: &str) -> u32 {
        // 2026-07-30: For standard LLVM types, use direct alignment (below).
        // Only query the universe for non-standard types (struct types, typed enums),
        // matching by BOTH LLVM type string AND type name to avoid finding wrong
        // entries (e.g., a struct with alignment 2 whose LLVM type resolves to "float").
        if !matches!(
            ty,
            "i8" | "i16" | "i32" | "i64" | "i128" | "float" | "double" | "half" | "bfloat" | "ptr"
        ) {
            if let Some(u) = &self.ctx.type_universe {
                for rt in u.types.values() {
                    let rt_ll = self.llvm_type(&Type::Custom(rt.name.clone()));
                    if rt_ll == ty && rt.alignment > 0 {
                        return rt.alignment as u32;
                    }
                }
            }
        }
        // 2026-07-29: Derive alignment from LLVM bit width for integer types.
        // Covers i8/i16/i32/i64/i128 and any future integer width — bits / 8.
        if let Some(bits) = ty.strip_prefix('i').and_then(|s| s.parse::<u32>().ok()) {
            let a = bits / 8;
            if a > 0 {
                return a;
            }
        }
        // Named floating-point, pointer, and other types.
        match ty {
            "double" | "fp128" => 8,
            "float" => 4,
            "half" | "bfloat" => 2,
            "ptr" => 8,
            _ => 8,
        }
    }

    pub(super) fn declare_state_type(&mut self, out: &mut String) {
        // Emit %CellState.<name> types for persistent cells (used by thread functions)
        // 2026-07-19: Sorted for deterministic IR.
        let mut sorted_cell_types: Vec<&String> = self.ctx.cell_state_types.keys().collect();
        sorted_cell_types.sort();
        for cell_name in &sorted_cell_types {
            let (cs_imap, cs_tys) = &self.ctx.cell_state_types[*cell_name];
            write!(out, "%CellState.{} = type {{ ", cell_name).ok();
            for (i, f) in cs_tys.iter().enumerate() {
                if i > 0 {
                    write!(out, ", ").ok();
                }
                write!(out, "{}", f).ok();
            }
            writeln!(out, " }}").ok();
        }

        if self.ctx.field_types.is_empty() {
            writeln!(out, "%State = type {{ i64 }}").ok();
            // 2026-09-06 (ISR plan): the shared state global — after the
            // %State type (globals precede nothing else here; ISR bodies
            // and main's emit_state_base alias both reference it).
            if self.ctx.state_is_global {
                writeln!(out, "@__briev_state = global %State zeroinitializer").ok();
            }
            return;
        }
        // 2026-07-04: Emit chunk struct definitions so SROA can decompose
        // each chunk into scalar registers.  Each chunk has ≤CHUNK fields
        // (15).  The monolithic %State is kept for backward compat with
        // non-routed paths (old EmitInlineSsa/b, @init_state).
        // 2026-07-31: Phase 3 (§8.2) — chunk cap from config/ir-lowering.toml.
        let chunk_size = crate::config_tuning::ir_lowering().max_fields_per_alloca;
        let total = self.ctx.field_types.len();
        let num_chunks = (total + chunk_size - 1) / chunk_size;
        for chunk in 0..num_chunks {
            let start = chunk * chunk_size;
            let end = std::cmp::min(start + chunk_size, total);
            write!(out, "%StateChunk{} = type {{ ", chunk).ok();
            for i in start..end {
                if i > start {
                    write!(out, ", ").ok();
                }
                write!(out, "{}", self.ctx.field_types[i]).ok();
            }
            writeln!(out, " }}").ok();
        }
        write!(out, "%State = type {{ ").ok();
        for (i, f) in self.ctx.field_types.iter().enumerate() {
            if i > 0 {
                write!(out, ", ").ok();
            }
            write!(out, "{}", f).ok();
        }
        writeln!(out, " }}").ok();
        // 2026-09-06 (ISR plan): the shared state global — after the %State
        // type definition (ISR bodies run on the hardware stack, outside
        // main's frame; the global is the only state they can share).
        if self.ctx.state_is_global {
            writeln!(out, "@__briev_state = global %State zeroinitializer").ok();
        } else if self.large_host_state_uses_static_storage() {
            writeln!(
                out,
                "@__briev_state = private global %State zeroinitializer, align 8"
            )
            .ok();
        }
    }

    //
    // WHY emit_init_state as a separate function AND emit_inline_init_stores:
    //   Two callers need init logic. The main reactor loop uses the inline path
    //   (emit_inline_init_stores) so SROA can scalarize %State. But library-mode
    //   and external-C callers (via __briev_init_state) need a callable function
    //   that returns an initialized ptr — those callers don't have an alloca
    //   to inline into, so they need @init_state as a named function. Both share
    //   the same store logic; the tradeoff is SROA opportunity (inline) vs callable
    //   interface (function).
    /// 2026-07-03: Shared field initializer value emitter. Handles the
    /// match-on-init_expr dispatch for field initialization, shared by
    /// emit_init_state and emit_inline_init_stores. Arguments:
    ///   - reg_suffix: suffix for intermediate register names (e.g. "s", "b").
    ///     Use format!("%ip_{}{}", idx, suffix) to generate stable names.
    /// 2026-07-31 (A7): `let x: T = val` where T declares `op Init: init(#Lh,#Rh)`
    /// — allocate the struct, call the Init member (self-bound) with the value,
    /// and store the instance address into the field slot. Returns false when
    /// the field's type has no Init-op binding.
    fn emit_init_op_construction(
        &mut self,
        out: &mut String,
        indent: &str,
        field_name: &str,
        idx: usize,
        init_expr: Option<&Expr>,
    ) -> bool {
        let briev_ty = match self.ctx.field_briev_types.get(idx) {
            Some(Type::Custom(n)) => n.clone(),
            Some(Type::Applied(n, _)) => n.clone(),
            _ => String::new(),
        };
        // 2026-08-28 (fixed-size array init): a Vector-typed field with a
        // list initializer (`let a: String[3] = ["ab", "c", "def"]`)
        // constructs by storing the elements DIRECTLY into the `[N x T]`
        // column — an array type has no op surface (no Init member), and the
        // bare Expr::List otherwise reaches codegen and panics. String/Blob
        // element registers are already ptrs and the column element type
        // (vector_array_llvm_type) is ptr/i64 — store at the column's
        // element ABI width.
        if let (Some(crate::ast::Expr::List(elems)), Some(Type::Vector(inner, _))) =
            (init_expr, self.ctx.field_briev_types.get(idx))
        {
            let col_ty = self
                .ctx
                .field_types
                .get(idx)
                .cloned()
                .unwrap_or_else(|| "i64".to_string());
            // The column's ELEMENT ABI width (vector_array_llvm_type): Ptr
            // inners hold i64 handles; everything else is its llvm_type.
            let elem_llvm = match inner.as_ref() {
                Type::Ptr(_) | Type::PtrConst(_) => "i64".to_string(),
                t => self.llvm_type(t),
            };
            for (i, e) in elems.iter().enumerate() {
                let col_gep = self.fun.gen_reg();
                writeln!(
                    out,
                    "  {} = getelementptr inbounds %State, ptr %state, i32 0, i32 {}",
                    col_gep, idx
                )
                .ok();
                let elem_gep = self.fun.gen_reg();
                writeln!(
                    out,
                    "  {} = getelementptr {}, ptr {}, i64 0, i64 {}",
                    elem_gep, col_ty, col_gep, i
                )
                .ok();
                let val_tmp = self.fun.gen_reg();
                let val = self.emit_expr_inner(out, &val_tmp, e, indent);
                let store_val = self.ensure_typed_value(
                    out,
                    indent,
                    &elem_llvm,
                    &val.name,
                    Some(val.ty.clone()),
                    self.ctx.type_universe.clone().as_ref(),
                );
                writeln!(out, "  store {} {}, ptr {}", elem_llvm, store_val, elem_gep).ok();
            }
            return true;
        }
        // 2026-08-16 (hashmap redesign): a hand-written collection obj
        // (`obj HashMap<K,V>`) state field constructs through its `op Init`
        // member — verified below via operator_defs["<base>"].
        // 2026-07-31 (A8): a generic field (`let q: RingBuffer<Int> = 0`)
        // monomorphizes to the applied key.
        let field_ty_clone = self.ctx.field_briev_types.get(idx).cloned();
        let type_key = match field_ty_clone.as_ref() {
            Some(ty) => self.resolve_obj_key(ty),
            None => None,
        }
        .unwrap_or_else(|| briev_ty.clone());
        let defs = self
            .ctx
            .operator_defs
            .get(&briev_ty)
            .cloned()
            .unwrap_or_default();
        let init_def = match defs.iter().find(|d| d.op == "Init") {
            Some(d) => d.clone(),
            None => return false,
        };
        let fn_name = match init_def.impl_args.as_ref() {
            Some(crate::ast::PropertyValue::Identifier(s)) => s.clone(),
            Some(crate::ast::PropertyValue::List(items)) => match items.first() {
                Some(crate::ast::PropertyValue::Identifier(f)) => f.clone(),
                _ => return false,
            },
            _ => return false,
        };
        let members = self
            .ctx
            .obj_members
            .get(&type_key)
            .cloned()
            .unwrap_or_default();
        let member = members
            .iter()
            .find(|m| super::emit_expr::member_briev_name(m) == fn_name)
            .cloned();
        let Some(member) = member else {
            return false;
        };
        // 2026-08-16 (slice-6 deletion): an EMPTY literal (`let q: Q = []`)
        // constructs via `op InitEmpty` — the zero-arg construction member,
        // never a hardcoded heap-seq block (a coll obj's value must be the
        // `[data, cap, len]` tier block, and a heap-seq `[0]` block misread
        // data/cap/len garbage). `op Init` is the ONE-ELEMENT construction;
        // an empty init must route to InitEmpty BEFORE the Init path allocates
        // a `data` buffer.
        if matches!(init_expr, Some(crate::ast::Expr::List(e)) if e.is_empty()) {
            let empty_def = defs.iter().find(|d| d.op == "InitEmpty").cloned();
            let empty_member = match empty_def.as_ref().and_then(|d| d.impl_args.as_ref()) {
                Some(crate::ast::PropertyValue::Identifier(s)) => members
                    .iter()
                    .find(|m| super::emit_expr::member_briev_name(m) == s)
                    .cloned(),
                _ => None,
            };
            if let Some(empty_member) = empty_member {
                let size = self.struct_type_size(&type_key);
                let inst = self.fun.gen_reg();
                // A collection state field stores this handle in %State. It
                // must outlive init_state; a stack alloca dangles immediately
                // (the first scan/page read then traps or reads garbage).
                writeln!(out, "{}{} = call ptr @malloc(i64 {})", indent, inst, size).ok();
                let addr = self.fun.gen_reg();
                let hw = format!("i{}", self.ctx.int_bits);
                writeln!(out, "{}{} = ptrtoint ptr {} to {}", indent, addr, inst, hw).ok();
                let box_recv = crate::backend::llvm::TypedRegister {
                    name: addr.clone(),
                    ty: Type::Custom(type_key.clone()),
                };
                let out_tmp = self.fun.gen_reg();
                self.emit_member_body(
                    out,
                    &out_tmp,
                    super::emit_expr::MemberInvocation {
                        recv_reg: &box_recv,
                        type_name: &type_key,
                        member: &empty_member,
                        arg_regs: &[],
                        prefix: None,
                    },
                    indent,
                );
                // 2026-08-28 (List.init bug): the InitEmpty member body fills
                // the LOCAL instance block via the boxed self, but the column
                // store was skipped — the State slot kept garbage and the
                // first insert dereferenced it (segfault on the first push).
                // Store the handle like the Expr::List branch below does.
                let gep = self.fun.gen_reg();
                writeln!(
                    out,
                    "{}{} = getelementptr inbounds %State, ptr %state, i32 0, i32 {}",
                    indent, gep, idx
                )
                .ok();
                let field_ty = self
                    .ctx
                    .field_types
                    .get(idx)
                    .cloned()
                    .unwrap_or_else(|| "i64".to_string());
                writeln!(out, "{}store {} {}, ptr {}", indent, field_ty, addr, gep).ok();
                return true;
            }
            return false;
        }
        // A collection-valued initializer (`let xs: List<T> = make_items()`)
        // binds the constructed handle DIRECTLY. Wrapping it through `op Init`
        // would build a fresh one-element collection containing the handle.
        let mut pre_emitted: Option<crate::backend::llvm::TypedRegister> = None;
        if !matches!(init_expr, Some(crate::ast::Expr::List(_))) {
            if let Some(e) = init_expr {
                let tmp = self.fun.gen_reg();
                let vr = self.emit_expr_inner(out, &tmp, e, indent);
                if self.resolve_obj_key(&vr.ty).as_deref() == Some(type_key.as_str()) {
                    let gep = self.fun.gen_reg();
                    writeln!(
                        out,
                        "{}{} = getelementptr inbounds %State, ptr %state, i32 0, i32 {}",
                        indent, gep, idx
                    )
                    .ok();
                    let field_ty = self
                        .ctx
                        .field_types
                        .get(idx)
                        .cloned()
                        .unwrap_or_else(|| "i64".to_string());
                    let store_val = self.ensure_typed_value(
                        out,
                        indent,
                        &field_ty,
                        &vr.name,
                        Some(vr.ty.clone()),
                        self.ctx.type_universe.clone().as_ref(),
                    );
                    writeln!(
                        out,
                        "{}store {} {}, ptr {}",
                        indent, field_ty, store_val, gep
                    )
                    .ok();
                    return true;
                }
                pre_emitted = Some(vr);
            }
        }
        // Allocate the instance storage and pass its address as `self`.
        // The constructed handle lands in %State, so the storage is heap-owned.
        let size = self.struct_type_size(&type_key);
        let inst = self.fun.gen_reg();
        writeln!(out, "{}{} = call ptr @malloc(i64 {})", indent, inst, size).ok();
        let addr = self.fun.gen_reg();
        // 2026-08-11 (wasm32 obj-member fix): obj instance handles are
        // i{int_bits} (i32 on wasm32), not hardcoded i64.
        let hw = format!("i{}", self.ctx.int_bits);
        writeln!(out, "{}{} = ptrtoint ptr {} to {}", indent, addr, inst, hw).ok();
        let recv_reg = crate::backend::llvm::TypedRegister {
            name: addr.clone(),
            ty: Type::Custom(type_key.clone()),
        };
        let mut arg_regs: Vec<(String, Type)> = Vec::new();
        // 2026-08-12 (Iterable protocol, slice 2 gap 3 / type-directed
        // literals, SPEC §16.3): `let x: List<Int> = [e0, e1]` lowers through
        // the collection's OWN construction members — `op Init(e0)` then
        // `op InsertAt(e1)` — never through a hardcoded `[len][elem]` heap
        // buffer. The old path passed the WHOLE literal as init's single
        // element (storing the buffer/sentinel address into data[0]).
        if let Some(crate::ast::Expr::List(elems)) = init_expr {
            let box_recv = crate::backend::llvm::TypedRegister {
                name: addr.clone(),
                ty: Type::Custom(type_key.clone()),
            };
            if elems.is_empty() {
                // An EMPTY literal (`let x: List<Int> = []`) constructs a
                // zero-length collection via the collection's zero-arg
                // construction member (op InitEmpty) — never a hardcoded
                // empty sentinel.
                let empty_member = {
                    let empty_def = defs.iter().find(|d| d.op == "InitEmpty").cloned();
                    empty_def.and_then(|d| match d.impl_args.as_ref() {
                        Some(crate::ast::PropertyValue::Identifier(s)) => members
                            .iter()
                            .find(|m| super::emit_expr::member_briev_name(m) == s)
                            .cloned(),
                        _ => None,
                    })
                };
                if let Some(empty_member) = empty_member {
                    let out_tmp = self.fun.gen_reg();
                    self.emit_member_body(
                        out,
                        &out_tmp,
                        super::emit_expr::MemberInvocation {
                            recv_reg: &box_recv,
                            type_name: &type_key,
                            member: &empty_member,
                            arg_regs: &[],
                            prefix: None,
                        },
                        indent,
                    );
                }
            } else {
                // The tail-insert member — resolved ONCE (the box path and the
                // legacy path both consume it).
                let insert_member = {
                    let insert_def = defs.iter().find(|d| d.op == "InsertAt").cloned();
                    insert_def.and_then(|d| match d.impl_args.as_ref() {
                        Some(crate::ast::PropertyValue::Identifier(s)) => members
                            .iter()
                            .find(|m| super::emit_expr::member_briev_name(m) == s)
                            .cloned(),
                        _ => None,
                    })
                };
                // 2026-10-12 (SPEC §8.6.1 Option B): a `Collection<dyn Trait>`
                // whose dispatch form needs a tag (Switch/Vtable, per the
                // frontend's per-collection concrete-set analysis) stores each
                // element as a 16-byte TAGGED BOX `[tag, payload]` — tag = the
                // concrete's global per-trait index (the switch discriminant),
                // payload = the boxed-concrete handle. The buffer slot holds the
                // box's ADDRESS (8-byte stride unchanged); the read site
                // reconstructs the fat pointer the dispatch machinery consumes.
                // An Inline collection stores the payload handle directly (the
                // legacy shape) — no tag, no box.
                let dyn_trait = self
                    .ctx
                    .dyn_collection_info
                    .get(field_name)
                    .map(|i| i.trait_name.clone());
                let mut dyn_box = false;
                if let Some(trait_name) = dyn_trait {
                    let ctor = DynBoxCtor {
                        field_name,
                        trait_name: &trait_name,
                        type_key: &type_key,
                        box_recv: &box_recv,
                        init_member: Some(&member),
                        insert_member: insert_member.as_ref(),
                    };
                    dyn_box = self.dyn_collection_element_box(out, indent, elems, ctor);
                }
                if !dyn_box {
                    let arg_tmp = self.fun.gen_reg();
                    let first = self.emit_expr_inner(out, &arg_tmp, &elems[0], indent);
                    let out_tmp = self.fun.gen_reg();
                    self.emit_member_body(
                        out,
                        &out_tmp,
                        super::emit_expr::MemberInvocation {
                            recv_reg: &box_recv,
                            type_name: &type_key,
                            member: &member,
                            arg_regs: &[(first.name, first.ty)],
                            prefix: None,
                        },
                        indent,
                    );
                    if let Some(insert_member) = insert_member {
                        for e in elems.iter().skip(1) {
                            let arg_tmp = self.fun.gen_reg();
                            let ar = self.emit_expr_inner(out, &arg_tmp, e, indent);
                            let out_tmp = self.fun.gen_reg();
                            self.emit_member_body(
                                out,
                                &out_tmp,
                                super::emit_expr::MemberInvocation {
                                    recv_reg: &box_recv,
                                    type_name: &type_key,
                                    member: &insert_member,
                                    arg_regs: &[(ar.name, ar.ty)],
                                    prefix: None,
                                },
                                indent,
                            );
                        }
                    }
                }
            }
            // Store the instance address into the field slot.
            let gep = self.fun.gen_reg();
            writeln!(
                out,
                "{}{} = getelementptr inbounds %State, ptr %state, i32 0, i32 {}",
                indent, gep, idx
            )
            .ok();
            let field_ty = self
                .ctx
                .field_types
                .get(idx)
                .cloned()
                .unwrap_or_else(|| "i64".to_string());
            writeln!(out, "{}store {} {}, ptr {}", indent, field_ty, addr, gep).ok();
            let _ = field_name;
            return true;
        }
        if let Some(vr) = pre_emitted {
            arg_regs.push((vr.name, vr.ty));
        } else if let Some(e) = init_expr {
            let tmp = self.fun.gen_reg();
            let vr = self.emit_expr_inner(out, &tmp, e, indent);
            arg_regs.push((vr.name, vr.ty));
        }
        let out_tmp = self.fun.gen_reg();
        self.emit_member_body(
            out,
            &out_tmp,
            super::emit_expr::MemberInvocation {
                recv_reg: &recv_reg,
                type_name: &type_key,
                member: &member,
                arg_regs: &arg_regs,
                prefix: None,
            },
            indent,
        );
        // Store the instance address into the field slot.
        let gep = self.fun.gen_reg();
        writeln!(
            out,
            "{}{} = getelementptr inbounds %State, ptr %state, i32 0, i32 {}",
            indent, gep, idx
        )
        .ok();
        writeln!(
            out,
            "{}{} = getelementptr i8, ptr {}, i64 {}",
            indent,
            self.fun.gen_reg(),
            inst,
            0
        )
        .ok();
        // 2026-08-11 (wasm32 obj-member fix): the handle is i{int_bits} and
        // the state slot is the same width — store at the field's LLVM type,
        // not a hardcoded i64 (`store i64` into an i32 List slot is invalid).
        let field_ty = self
            .ctx
            .field_types
            .get(idx)
            .cloned()
            .unwrap_or_else(|| "i64".to_string());
        writeln!(out, "{}store {} {}, ptr {}", indent, field_ty, addr, gep).ok();
        let _ = field_name;
        true
    }

    /// 2026-10-12 (SPEC §8.6.1 Option B): construct a `Collection<dyn Trait>`
    /// whose dispatch form needs a tag (Switch) by storing each element as a
    /// 16-byte TAGGED BOX `[tag, payload]`. `true` when the box path was taken
    /// (the caller must skip the legacy raw-handle construction); `false` when
    /// the collection is not a tagged `dyn` (the caller uses the legacy path
    /// unchanged).
    ///
    /// The box's TAG is the concrete's GLOBAL per-trait index
    /// (`dyn_concrete_tag_of` — the same discriminant the dispatch switch
    /// selects on); the PAYLOAD is the boxed-concrete handle (what
    /// `emit_struct_literal` produces). The buffer slot holds the box's ADDRESS
    /// (the 8-byte stride is unchanged); the read site (the Index arm)
    /// reconstructs the fat pointer the dispatch machinery consumes.
    ///
    /// Only SYNTACTICALLY-provable elements are boxed (a struct literal names
    /// its concrete). The feasibility pre-pass (`dyn_element_tags`) makes the
    /// emit loop TOTAL: a bail MID-EMISSION would leave a partially-built
    /// collection under the caller's legacy re-run (the double-Init bug).
    fn dyn_collection_element_box(
        &mut self,
        out: &mut String,
        indent: &str,
        elems: &[Expr],
        ctor: DynBoxCtor<'_>,
    ) -> bool {
        // The caller gated on the frontend decision (any `dyn_collection_info`
        // entry boxes its elements — the tag is the dispatch discriminant for
        // any cardinality). The trait comes from the same entry via the ctor.
        let trait_name = ctor.trait_name.to_string();
        // Feasibility pre-pass — no emission before every step is proved.
        // An UNPROVABLE element (not a struct literal, no registered tag) can
        // never dispatch soundly (the read path reads the box tag; a raw
        // handle reads garbage) — reject with the fix instead of emitting a
        // crashing binary.
        let Some(tags) = self.dyn_element_tags(&trait_name, elems) else {
            panic!(
                "dyn collection element with no provable concrete in the '{}' initializer \
                 (an element that is not a constructor or `dyn` binding cannot carry a dispatch tag) — \
                 construct elements inline (`Type {{ .. }}`) or bind them via a `dyn`-annotated let first",
                ctor.field_name
            );
        };
        if elems.len() > 1 && ctor.insert_member.is_none() {
            return false;
        }
        let init_m = match ctor.init_member {
            Some(m) => m,
            None => return false,
        };
        // Emit loop — total (the pre-pass proved every step succeeds).
        for (i, e) in elems.iter().enumerate() {
            let member = if i == 0 {
                init_m
            } else {
                ctor.insert_member.unwrap()
            };
            let box_handle = self.emit_dyn_tagged_box(out, indent, e, tags[i].1);
            // Store the box handle into the collection (Init first, InsertAt rest).
            let out_tmp = self.fun.gen_reg();
            self.emit_member_body(
                out,
                &out_tmp,
                super::emit_expr::MemberInvocation {
                    recv_reg: ctor.box_recv,
                    type_name: ctor.type_key,
                    member,
                    arg_regs: &[(box_handle, Type::int())],
                    prefix: None,
                },
                indent,
            );
        }
        true
    }

    /// The per-element (concrete, global tag) pairs of a dyn collection
    /// literal, or `None` when any element's concrete is not syntactically
    /// provable (a struct literal names its concrete) or unregistered in the
    /// per-trait tag map. The SAME provenance rule the frontend analysis
    /// applies — the two derivations agree for a well-typed program.
    fn dyn_element_tags(&self, trait_name: &str, elems: &[Expr]) -> Option<Vec<(String, i64)>> {
        let mut tags = Vec::with_capacity(elems.len());
        for e in elems {
            let concrete = match e {
                crate::ast::Expr::StructLiteral { type_name, .. } => type_name.clone(),
                _ => return None,
            };
            let tag_key = format!("{}::{}", trait_name, concrete);
            tags.push((concrete, *self.ctx.dyn_concrete_tag_of.get(&tag_key)?));
        }
        Some(tags)
    }

    /// Emit ONE tagged box: evaluate the element (the boxed-concrete payload),
    /// malloc the 16-byte `[tag, payload]` block, store both slots, and return
    /// the box's i64 handle (what the collection's InsertAt/init stores into
    /// the data buffer).
    fn emit_dyn_tagged_box(
        &mut self,
        out: &mut String,
        indent: &str,
        e: &Expr,
        tag: i64,
    ) -> String {
        let arg_tmp = self.fun.gen_reg();
        let payload = self.emit_expr_inner(out, &arg_tmp, e, indent);
        let box_ptr = self.fun.gen_reg();
        writeln!(out, "{}{} = call ptr @malloc(i64 16)", indent, box_ptr).ok();
        let tag_slot = self.fun.gen_reg();
        writeln!(
            out,
            "{}{} = getelementptr inbounds [2 x i64], ptr {}, i32 0, i32 0",
            indent, tag_slot, box_ptr
        )
        .ok();
        writeln!(out, "{}store i64 {}, ptr {}", indent, tag, tag_slot).ok();
        let pay_slot = self.fun.gen_reg();
        writeln!(
            out,
            "{}{} = getelementptr inbounds [2 x i64], ptr {}, i32 0, i32 1",
            indent, pay_slot, box_ptr
        )
        .ok();
        writeln!(
            out,
            "{}store i64 {}, ptr {}",
            indent, payload.name, pay_slot
        )
        .ok();
        let box_handle = self.fun.gen_reg();
        writeln!(
            out,
            "{}{} = ptrtoint ptr {} to i64",
            indent, box_handle, box_ptr
        )
        .ok();
        box_handle
    }

    /// 2026-08-12 (Iterable protocol): construct a LOCAL collection value
    /// (`let xs: List<Int> = [2, 4, 6]` inside a body) through the collection's
    /// OWN construction members — `op Init(first)` + `op InsertAt(rest)`, or
    /// `op InitEmpty` for `[]` — and return the boxed handle. Previously a
    /// local List literal emitted the hardcoded `[len][elem]` heap-seq buffer,
    /// which the At/Count members (expecting the List STRUCT layout) read as
    /// garbage (segfault). Mirrors emit_init_op_construction for locals.
    /// 2026-10-12 (SPEC §8.6.1 Option B): a dyn-typed literal also returns the
    /// boxed-binding record — the CALLER (which owns the binding name) inserts
    /// it into `fun.dyn_boxed_bindings` (per-function, no name collisions).
    pub(super) fn construct_local_collection(
        &mut self,
        out: &mut String,
        indent: &str,
        briev_ty: &Type,
        list_literal: &Expr,
    ) -> Option<(TypedRegister, Option<LocalDynBoxed>)> {
        use crate::ast::TopLevel;
        let (base, args) = match briev_ty {
            Type::Custom(n) => (n.clone(), Vec::new()),
            Type::Applied(n, a) => (n.clone(), a.clone()),
            _ => return None,
        };
        let type_key = self
            .resolve_obj_key(briev_ty)
            .unwrap_or_else(|| base.clone());
        // Resolve the concrete monomorph's member bodies. `ensure_mono`
        // installs `List<T>`-substituted ops; using the base `List` bodies
        // here runs the generic element ABI against a concrete element type
        // (the invalid `trunc i64 <i32 handle>` list store).
        let members = self
            .ctx
            .obj_members
            .get(&type_key)
            .cloned()
            .or_else(|| self.ctx.obj_members.get(&base).cloned())
            .unwrap_or_default();
        let has = |op: &str| {
            members
                .iter()
                .any(|m| matches!(m, TopLevel::TypeDefOperator(d) if d.name == op))
        };
        // 2026-08-16 (Phase 3a): an INLINE-FIXED coll struct (`coll struct
        // Fixed { data: Int[4] }`) constructs the LITERAL DIRECTLY into its
        // inline `T[N]` array — no malloc-based op members, no [len] header.
        // This is the correct storage for a fixed coll: `::Length` == N, the
        // data field IS the array, and reads (`f.data[i]`, foreach via At)
        // GEP the same layout. The old path fell to the heap-seq literal
        // (emitted a [len][elems] buffer), misaligning every read by the
        // header.
        if matches!(
            self.ctx.coll_storage.get(&base),
            Some(crate::backend::llvm::coll_scaffold::CollStorage::InlineFixed)
        ) {
            let reg = self.construct_local_fixed_collection(out, indent, briev_ty, list_literal)?;
            return Some((reg, None));
        }
        // 2026-08-16 (hashmap redesign): a collection literal constructs when
        // the type declares the CONSTRUCTION ops — `op Init`/`op InitEmpty`/
        // `op InsertAt` in operator_defs (a hand-written `obj HashMap<K,V>`),
        // OR the Tier-2 surface (`op Count`+`op At`, a `coll`/List). Previously
        // ONLY Count+At qualified, so a map literal (Init+InsertAt, no At)
        // fell to the deleted heap-seq path. Literal construction is opt-in:
        // it works exactly when the type declares the ops.
        let defs_present = self
            .ctx
            .operator_defs
            .get(&base)
            .cloned()
            .unwrap_or_default();
        let has_construct_ops = defs_present
            .iter()
            .any(|d| d.op == "Init" || d.op == "InitEmpty" || d.op == "InsertAt");
        if !(has("Count") && has("At")) && !has_construct_ops {
            return None;
        }
        let defs = self
            .ctx
            .operator_defs
            .get(&base)
            .cloned()
            .unwrap_or_default();
        let size = self.struct_type_size(&type_key);
        let inst = self.fun.gen_reg();
        // 2026-08-13 (collection value lifetime): a LOCAL collection lives on
        // the HEAP, not the stack. A `let result: List<Int> = []` in a defn
        // returned its stack-alloca handle — the caller read a dead frame
        // (bytes()/split()/join() returned garbage). Same fix as struct
        // literals: the handle must survive the constructing function's return.
        writeln!(out, "{}{} = call ptr @malloc(i64 {})", indent, inst, size).ok();
        let hw = format!("i{}", self.ctx.int_bits);
        let addr = self.fun.gen_reg();
        writeln!(out, "{}{} = ptrtoint ptr {} to {}", indent, addr, inst, hw).ok();
        let box_recv = TypedRegister {
            name: addr.clone(),
            ty: Type::Custom(type_key.clone()),
        };
        let elems: Vec<Expr> = match list_literal {
            Expr::List(e) => e.clone(),
            _ => return None,
        };
        if elems.is_empty() {
            // `op InitEmpty` for the empty literal.
            let empty_member = defs
                .iter()
                .find(|d| d.op == "InitEmpty")
                .cloned()
                .and_then(|d| match d.impl_args.as_ref() {
                    Some(crate::ast::PropertyValue::Identifier(s)) => members
                        .iter()
                        .find(|m| super::emit_expr::member_briev_name(m) == s)
                        .cloned(),
                    _ => None,
                });
            if let Some(member) = empty_member {
                let out_tmp = self.fun.gen_reg();
                self.emit_member_body(
                    out,
                    &out_tmp,
                    super::emit_expr::MemberInvocation {
                        recv_reg: &box_recv,
                        type_name: &type_key,
                        member: &member,
                        arg_regs: &[],
                        prefix: None,
                    },
                    indent,
                );
            }
        } else {
            let init_member = defs.iter().find(|d| d.op == "Init").cloned().and_then(|d| {
                match d.impl_args.as_ref() {
                    Some(crate::ast::PropertyValue::Identifier(s)) => members
                        .iter()
                        .find(|m| super::emit_expr::member_briev_name(m) == s)
                        .cloned(),
                    _ => None,
                }
            });
            let insert_member = defs
                .iter()
                .find(|d| d.op == "InsertAt")
                .cloned()
                .and_then(|d| match d.impl_args.as_ref() {
                    Some(crate::ast::PropertyValue::Identifier(s)) => members
                        .iter()
                        .find(|m| super::emit_expr::member_briev_name(m) == s)
                        .cloned(),
                    _ => None,
                });
            // 2026-10-12 (SPEC §8.6.1 Option B): a dyn-typed LOCAL collection
            // boxes every element — the SAME contract as the top-level
            // construction. The read path reconstructs the fat pointer for a
            // boxed binding; the CALLER (which owns the binding name) records
            // the returned LocalDynBoxed in `fun.dyn_boxed_bindings`.
            if let Some(trait_name) =
                crate::analysis::dyn_concrete_sets::collection_dyn_trait(briev_ty)
            {
                let ctor = DynBoxCtor {
                    field_name: "local",
                    trait_name: &trait_name,
                    type_key: &type_key,
                    box_recv: &box_recv,
                    init_member: init_member.as_ref(),
                    insert_member: insert_member.as_ref(),
                };
                let boxed = self.construct_local_dyn_boxed(out, indent, &elems, ctor);
                return Some((
                    TypedRegister {
                        name: addr,
                        ty: briev_ty.clone(),
                    },
                    Some(boxed),
                ));
            }
            if let Some(member) = init_member {
                let element_type = self.insert_element_type_for(briev_ty);
                let first =
                    self.emit_contextual_operand(out, &elems[0], element_type.as_ref(), indent);
                let out_tmp = self.fun.gen_reg();
                self.emit_member_body(
                    out,
                    &out_tmp,
                    super::emit_expr::MemberInvocation {
                        recv_reg: &box_recv,
                        type_name: &type_key,
                        member: &member,
                        arg_regs: &[(first.name, first.ty)],
                        prefix: None,
                    },
                    indent,
                );
            }
            if let Some(member) = insert_member {
                for e in elems.iter().skip(1) {
                    let element_type = self.insert_element_type_for(briev_ty);
                    let ar = self.emit_contextual_operand(out, e, element_type.as_ref(), indent);
                    let out_tmp = self.fun.gen_reg();
                    self.emit_member_body(
                        out,
                        &out_tmp,
                        super::emit_expr::MemberInvocation {
                            recv_reg: &box_recv,
                            type_name: &type_key,
                            member: &member,
                            arg_regs: &[(ar.name, ar.ty)],
                            prefix: None,
                        },
                        indent,
                    );
                }
            }
        }
        let _ = args;
        Some((
            TypedRegister {
                name: addr,
                ty: briev_ty.clone(),
            },
            None,
        ))
    }

    /// 2026-10-12 (SPEC §8.6.1 Option B): the dyn-typed arm of a LOCAL
    /// collection literal — box every element into the 16-byte `[tag, payload]`
    /// shape, store through the collection's construction members, and return
    /// the boxed-binding record. Panics on an unprovable element (a tag-less dyn
    /// element can never dispatch soundly — reject with the fix, never emit a
    /// crashing binary).
    fn construct_local_dyn_boxed(
        &mut self,
        out: &mut String,
        indent: &str,
        elems: &[Expr],
        ctor: DynBoxCtor<'_>,
    ) -> LocalDynBoxed {
        let trait_name = ctor.trait_name.to_string();
        // Feasibility pre-pass — the emit loop must be total (a bail
        // mid-emission would double-construct under the legacy path).
        let Some(tags) = self.dyn_element_tags(&trait_name, elems) else {
            panic!(
                "dyn collection element with no provable concrete in the local '{}' initializer \
                 (an element that is not a constructor or `dyn` binding cannot carry a dispatch tag) — \
                 construct elements inline (`Type {{ .. }}`) or bind them via a `dyn`-annotated let first",
                ctor.field_name
            );
        };
        if elems.len() > 1 && ctor.insert_member.is_none() {
            panic!(
                "local '{}' is a {}-element dyn collection but its type declares `op Init` \
                 without an `op InsertAt` binding — the tail elements cannot construct",
                ctor.field_name,
                elems.len()
            );
        }
        let init_m = match ctor.init_member {
            Some(m) => m,
            None => panic!(
                "local '{}' is a non-empty dyn collection but its type declares no `op Init` \
                 binding — the first element cannot construct",
                ctor.field_name
            ),
        };
        for (i, e) in elems.iter().enumerate() {
            let member = if i == 0 {
                init_m
            } else {
                ctor.insert_member.unwrap()
            };
            let box_handle = self.emit_dyn_tagged_box(out, indent, e, tags[i].1);
            let out_tmp = self.fun.gen_reg();
            self.emit_member_body(
                out,
                &out_tmp,
                super::emit_expr::MemberInvocation {
                    recv_reg: ctor.box_recv,
                    type_name: ctor.type_key,
                    member,
                    arg_regs: &[(box_handle, Type::int())],
                    prefix: None,
                },
                indent,
            );
        }
        let mut concrete_set = std::collections::BTreeSet::new();
        for (c, _) in &tags {
            concrete_set.insert(c.clone());
        }
        let dispatch_form = crate::analysis::dyn_concrete_sets::dispatch_form_for(&concrete_set);
        LocalDynBoxed {
            binding: ctor.field_name.to_string(),
            info: crate::analysis::dyn_concrete_sets::DynCollectionInfo {
                trait_name,
                concrete_set,
                dispatch_form,
            },
        }
    }

    /// 2026-08-16 (hashmap redesign): construct a LOCAL collection VALUE from
    /// a SEED (`let m: HashMap<K,V> = 0`) through its `op Init` member —
    /// allocate the struct, call `init(seed)` self-bound, box the handle.
    /// Mirrors `emit_init_op_construction`'s non-List path for the heap-local
    /// case. Previously a scalar-seed collection-typed local bound the RAW
    /// value (a NULL/0 handle), so any member call (insert/get/Count#)
    /// dereferenced garbage — for ANY collection obj (RingBuffer, Stack,
    /// HashMap). Returns None when the type has no `op Init` binding.
    /// 2026-08-18 (Phase C): the seed REGISTER is passed in — the caller emits
    /// the RHS once and decides whether it is a genuine scalar seed (a
    /// collection-valued RHS binds directly, never wrapped in `op Init`).
    pub(super) fn construct_local_collection_seed(
        &mut self,
        out: &mut String,
        indent: &str,
        briev_ty: &Type,
        seed: TypedRegister,
    ) -> Option<TypedRegister> {
        let (base, type_key) = match briev_ty {
            Type::Custom(n) => (n.clone(), n.clone()),
            Type::Applied(n, _) => {
                let key = self.resolve_obj_key(briev_ty).unwrap_or_else(|| n.clone());
                (n.clone(), key)
            }
            _ => return None,
        };
        let defs = self
            .ctx
            .operator_defs
            .get(&base)
            .cloned()
            .unwrap_or_default();
        let init_def = defs.iter().find(|d| d.op == "Init")?;
        let fn_name = match init_def.impl_args.as_ref() {
            Some(crate::ast::PropertyValue::Identifier(s)) => s.clone(),
            _ => return None,
        };
        let members = self
            .ctx
            .obj_members
            .get(&type_key)
            .cloned()
            .unwrap_or_default();
        let member = members
            .iter()
            .find(|m| super::emit_expr::member_briev_name(m) == fn_name)
            .cloned()?;
        let size = self.struct_type_size(&type_key);
        let inst = self.fun.gen_reg();
        // Heap lifetime: the handle must survive the constructing function's
        // return (same rule as construct_local_collection).
        writeln!(out, "{}{} = call ptr @malloc(i64 {})", indent, inst, size).ok();
        let hw = format!("i{}", self.ctx.int_bits);
        let addr = self.fun.gen_reg();
        writeln!(out, "{}{} = ptrtoint ptr {} to {}", indent, addr, inst, hw).ok();
        let box_recv = TypedRegister {
            name: addr.clone(),
            ty: Type::Custom(type_key.clone()),
        };
        let out_tmp = self.fun.gen_reg();
        self.emit_member_body(
            out,
            &out_tmp,
            super::emit_expr::MemberInvocation {
                recv_reg: &box_recv,
                type_name: &type_key,
                member: &member,
                arg_regs: &[(seed.name, seed.ty)],
                prefix: None,
            },
            indent,
        );
        Some(TypedRegister {
            name: addr,
            ty: briev_ty.clone(),
        })
    }

    /// 2026-08-18 (BUGS.md defn-param mutation): a POOLED INSTANCE used as a
    /// VALUE (a defn argument, `term` return) has NO scalar register — its
    /// fields live in the state's pooled columns and the identifier arm emits
    /// an undefined `@name` global. Materialize a BOX: malloc the struct size,
    /// copy each pooled column field into the box at its struct offset, and
    /// return the box handle. The callee's member calls then write the box
    /// (the boxed self path) and the returned handle carries the mutations.
    /// This is the storage-class rule "locals box": a pooled instance that
    /// flows into a VALUE context boxes.
    pub(super) fn box_pooled_instance_value(
        &mut self,
        out: &mut String,
        indent: &str,
        name: &str,
    ) -> Option<TypedRegister> {
        let (prefix, row) = self.unpacked_instance_prefix(name)?;
        let base = self
            .ctx
            .obj_instance_inits
            .get(&prefix)
            .map(|(b, _)| b.clone())
            .unwrap_or(prefix);
        Some(self.box_pooled_instance_from_row(out, indent, &base, &row))
    }

    /// 2026-10-20 (obj-globals): the row-level core of
    /// `box_pooled_instance_value` — materialize a box from an INSTANCE'S
    /// POOL ROW without needing the binding name. Used by the explicit-
    /// receiver member path (a pooled receiver passed to a member that
    /// declares its receiver parameter has no single address in the columns;
    /// boxing row-by-row supplies one, matching the value-context rule).
    pub(super) fn box_pooled_instance_from_row(
        &mut self,
        out: &mut String,
        indent: &str,
        base: &str,
        row: &str,
    ) -> TypedRegister {
        let fields = self.ctx.struct_types.get(base).cloned().unwrap_or_default();
        let size = self.struct_type_size(base).max(8);
        let alloc = self.fun.gen_reg();
        writeln!(out, "{}{} = call ptr @malloc(i64 {})", indent, alloc, size).ok();
        let hw = format!("i{}", self.ctx.int_bits);
        let addr = self.fun.gen_reg();
        writeln!(out, "{}{} = ptrtoint ptr {} to {}", indent, addr, alloc, hw).ok();
        let box_p = self.fun.gen_reg();
        writeln!(out, "{}{} = inttoptr {} {} to ptr", indent, box_p, hw, addr).ok();
        for (fname, fty) in fields {
            let slot = format!("{}.{}", base, fname);
            let Some(&idx) = self.ctx.field_index_map.get(&slot) else {
                continue;
            };
            let (row_p, _row_ty, load_ty) = self.emit_instance_column_row(out, indent, idx, row);
            let val = self.fun.gen_reg();
            writeln!(out, "{}{} = load {}, ptr {}", indent, val, load_ty, row_p).ok();
            let off = self.lookup_field_offset(base, &fname);
            let gep = self.fun.gen_reg();
            writeln!(
                out,
                "{}{} = getelementptr i8, ptr {}, i64 {}",
                indent, gep, box_p, off
            )
            .ok();
            // 2026-10-28: boxes use native member widths, as the inverse
            // pool-publication path does. Word stores overrun packed Bool/Float
            // members; retire this conversion when pools share boxed storage.
            let native_ty = self.llvm_type(&fty);
            let store_val = match () {
                _ if load_ty == native_ty => val,
                _ if native_ty == "ptr" => {
                    let pointer = self.fun.gen_reg();
                    writeln!(
                        out,
                        "{}{} = inttoptr {} {} to ptr",
                        indent, pointer, load_ty, val
                    )
                    .ok();
                    pointer
                }
                _ => self.ensure_typed_value(
                    out,
                    indent,
                    &native_ty,
                    &val,
                    Some(Type::bits(64)),
                    self.ctx.type_universe.clone().as_ref(),
                ),
            };
            writeln!(
                out,
                "{}store {} {}, ptr {}",
                indent, native_ty, store_val, gep
            )
            .ok();
        }
        TypedRegister {
            name: addr,
            ty: Type::Custom(base.to_string()),
        }
    }

    /// 2026-08-16 (Phase 3a, coll struct literal construction): build a LOCAL
    /// INLINE-FIXED coll value (`let f: Fixed = [1,2,3,4]`) by storing the
    /// literal elements DIRECTLY into the inline `data: T[N]` array. Layout:
    /// malloc(struct_size) → inttoptr → GEP byte offset of the sequence member
    /// → GEP `[N x T], i64 0, i64 i` → store element i. No [len] header, no
    /// cap/len slots (SPEC §8.10: coll struct length == capacity == N).
    /// Mirrors the boxed struct-literal lifetime: a heap malloc so the handle
    /// survives the constructing function's return.
    fn construct_local_fixed_collection(
        &mut self,
        out: &mut String,
        indent: &str,
        briev_ty: &Type,
        list_literal: &Expr,
    ) -> Option<TypedRegister> {
        let (base, type_key) = match briev_ty {
            Type::Custom(n) => (n.clone(), n.clone()),
            Type::Applied(n, _) => {
                let key = self.resolve_obj_key(briev_ty).unwrap_or_else(|| n.clone());
                (n.clone(), key)
            }
            _ => return None,
        };
        let elems: Vec<&Expr> = match list_literal {
            Expr::List(e) => e.iter().collect(),
            _ => return None,
        };
        let n = self.coll_fixed_length(briev_ty) as usize;
        // 2026-08-16: an over-length literal must NEVER fall back to the
        // heap-seq path (it would misalign the inline array by the [len]
        // header and silently construct the wrong value). The typechecker
        // rejects it; codegen defends in depth with a hard error.
        if elems.len() > n {
            panic!(
                "coll struct '{}' capacity is {} elements; literal has {} — \
                 an over-length literal for a fixed coll must be a compile error",
                base,
                n,
                elems.len()
            );
        }
        let size = self.struct_type_size(&type_key);
        let inst = self.fun.gen_reg();
        writeln!(out, "{}{} = call ptr @malloc(i64 {})", indent, inst, size).ok();
        // 2026-11-03: omitted fixed-collection elements are zero initialized.
        // Keep this until destination analysis proves every image byte written.
        writeln!(
            out,
            "{indent}call void @llvm.memset.p0.i64(ptr {inst}, i8 0, i64 {size}, i1 false)"
        )
        .ok();
        let hw = format!("i{}", self.ctx.int_bits);
        let addr = self.fun.gen_reg();
        writeln!(out, "{}{} = ptrtoint ptr {} to {}", indent, addr, inst, hw).ok();
        // The sequence member's byte offset within the struct (the data
        // field). For a coll struct with one array member it is offset 0, but
        // compute it so any future layout change stays correct.
        let fields = self
            .ctx
            .struct_types
            .get(&type_key)
            .cloned()
            .unwrap_or_default();
        let mut offset: u64 = 0;
        let mut data_ty: Option<Type> = None;
        let packed = self.ctx.packed_structs.contains(&type_key);
        for (fname, fty) in &fields {
            let _ = fname;
            if data_ty.is_none() && !packed {
                if matches!(fty, Type::Vector(_, _)) {
                    data_ty = Some(fty.clone());
                    break;
                }
                offset += self.field_storage_size(fty);
            }
        }
        let data_ty = data_ty?;
        let data_gep = self.fun.gen_reg();
        writeln!(
            out,
            "{}{} = getelementptr i8, ptr {}, i64 {}",
            indent, data_gep, inst, offset
        )
        .ok();
        let agg_ty = self
            .vector_array_llvm_type(&data_ty)
            .unwrap_or_else(|| "i64".to_string());
        let Type::Vector(element, _) = &data_ty else {
            return None;
        };
        let element_llvm = self.array_element_llvm_type(element);
        for (i, e) in elems.iter().enumerate() {
            let idx = i as i64;
            let elem_ptr = self.fun.gen_reg();
            writeln!(
                out,
                "{}{} = getelementptr {}, ptr {}, i64 0, i64 {}",
                indent, elem_ptr, agg_ty, data_gep, idx
            )
            .ok();
            let val_tmp = self.fun.gen_reg();
            let val = self.emit_expr_inner(out, &val_tmp, e, indent);
            if self.emit_non_scalar_store(out, indent, (&elem_ptr, element, &element_llvm), &val) {
                continue;
            }
            let store_val = self.ensure_typed_value(
                out,
                indent,
                &element_llvm,
                &val.name,
                Some(val.ty.clone()),
                self.ctx.type_universe.clone().as_ref(),
            );
            writeln!(
                out,
                "{}store {} {}, ptr {}",
                indent, element_llvm, store_val, elem_ptr
            )
            .ok();
        }
        let _ = base;
        Some(TypedRegister {
            name: addr,
            ty: briev_ty.clone(),
        })
    }

    /// 2026-08-07 (object instance pools): run an UNPACKED obj instance's
    /// Init member against its prefixed top-level slots during init_state —
    /// `let b: Box<Int, 5> = 0` runs `init` with `self_prefix` = "b", so
    /// `data[0] = v` and `total = 1` write the `b.data`/`b.total` slots.
    fn emit_instance_init(
        &mut self,
        out: &mut String,
        indent: &str,
        init: &(String, String, Expr),
    ) {
        let (name, base_raw, init_expr) = init;
        // 2026-08-28 (Phase 3): the tuple's base is the MONO key; the pool
        // slot keys, operator_defs, obj_members, and self_prefix are all
        // keyed by the BASE — normalize once here.
        let base = Self::pool_base(base_raw);
        // 2026-08-12 (Iterable protocol, slice 2 gap 1): a StructLiteral
        // (`Counter { count: 5 }`) seeds the pooled instance's SLOTS directly —
        // no `op Init` member needed. The literal's field values are the slot
        // initial values (SPEC §16.3 type-directed construction for plain objs).
        if let crate::ast::Expr::StructLiteral { fields, .. } = init_expr {
            for (mname, value) in fields {
                let slot = format!("{}.{}", base, mname);
                let Some(&idx) = self.ctx.field_index_map.get(&slot) else {
                    continue;
                };
                let col_ty = self.ctx.field_types[idx].clone();
                let base_gep = self.emit_state_gep(out, indent, "si", "%state", idx);
                let gep = self.fun.gen_reg();
                writeln!(
                    out,
                    "{}{} = getelementptr {}, ptr {}, i64 0, i64 0",
                    indent, gep, col_ty, base_gep
                )
                .ok();
                let val_tmp = self.fun.gen_reg();
                let val = self.emit_expr_inner(out, &val_tmp, value, indent);
                // 2026-10-07 (BUGS.md:8800): the store target is the column's
                // row-0 element, so the store type is the column's INNER type
                // (strip the row dimension) — NOT the column array type. The
                // old code used `field_briev_types[idx]` (the column Vector)
                // and emitted `store [1 x ptr] <ptr>, ptr <elem>` → invalid IR
                // ("'%t3' defined with type 'ptr' but expected '[1 x ptr]'").
                // Mirrors `emit_instance_column_row`'s load_ty computation.
                let load_ty = col_ty
                    .strip_prefix('[')
                    .and_then(|rest| rest.split_once('x'))
                    .map(|(_, t)| t.trim().trim_end_matches(']').trim().to_string())
                    .unwrap_or_else(|| "i64".to_string());
                let store_val = self.ensure_typed_value(
                    out,
                    indent,
                    &load_ty,
                    &val.name,
                    Some(val.ty.clone()),
                    self.ctx.type_universe.clone().as_ref(),
                );
                writeln!(
                    out,
                    "{}store {} {}, ptr {}",
                    indent, load_ty, store_val, gep
                )
                .ok();
            }
            return;
        }
        let defs = self
            .ctx
            .operator_defs
            .get(base)
            .cloned()
            .unwrap_or_default();
        let init_def = match defs.iter().find(|d| d.op == "Init") {
            Some(d) => d.clone(),
            None => return,
        };
        let fn_name = match init_def.impl_args.as_ref() {
            Some(crate::ast::PropertyValue::Identifier(s)) => s.clone(),
            _ => return,
        };
        let members = self.ctx.obj_members.get(base).cloned().unwrap_or_default();
        let member = members
            .iter()
            .find(|m| super::emit_expr::member_briev_name(m) == fn_name)
            .cloned();
        let Some(member) = member else {
            return;
        };
        let mut arg_regs: Vec<(String, Type)> = Vec::new();
        let tmp = self.fun.gen_reg();
        let vr = self.emit_expr_inner(out, &tmp, init_expr, indent);
        arg_regs.push((vr.name, vr.ty));
        let out_tmp = self.fun.gen_reg();
        let recv_reg = crate::backend::llvm::TypedRegister {
            name: "0".to_string(),
            ty: Type::Custom(base.to_string()),
        };
        self.emit_member_body(
            out,
            &out_tmp,
            super::emit_expr::MemberInvocation {
                recv_reg: &recv_reg,
                type_name: base,
                member: &member,
                arg_regs: &arg_regs,
                prefix: Some((base.to_string(), "0".to_string())),
            },
            indent,
        );
    }

    /// 2026-08-07 (object instance pools): allocate the DEPENDENT pools'
    /// heap buffers at program init. Each dependent base's columns are
    /// malloc'd to `(rows) * elem_size`, where `rows = static_rows +
    /// Σ multiplier×bound_expr` (SPEC §16.6 dependent bounds), the sum of all
    /// proven runtime bounds. Runs AFTER the field-init stores (so bound
    /// fields like `N` are readable) and BEFORE the static instance inits
    /// (row 0 lives at the buffer start). The pool is predictably
    /// inexhaustible: the buffer holds the sum of all runtime bounds, and the
    /// bound expressions are the countdown loop limits — the pool can never
    /// be exhausted during the program.
    fn emit_dependent_pool_buffers(&mut self, out: &mut String, indent: &str) {
        // Deterministic IR: iterate the dependent bases in sorted order.
        let mut bases: Vec<String> = self.ctx.dependent_pools.keys().cloned().collect();
        bases.sort();
        for base in &bases {
            // Owned copies (self is mutably borrowed below).
            let terms: Vec<crate::analysis::spawn_pool::DependentTerm> = self
                .ctx
                .dependent_pools
                .get(base)
                .cloned()
                .unwrap_or_default();
            let static_rows = self.ctx.spawn_pools.get(base).copied().unwrap_or(0) as i64;
            // rows = static_rows + Σ (multiplier × bound_expr) + 1. The bound
            // expressions read state fields that were initialized earlier in
            // this same function. The +1 is row 0 (the static instance): the
            // __spawn_next_<base> counter starts at 1, so the last spawned row
            // is index `total` — the buffer must hold total + 1 elements
            // (2026-08-08 Bug 3; without it the final row wrote OOB, hidden
            // only by malloc slop in spr.bv).
            let mut acc_reg: Option<String> = None;
            for term in terms {
                let vr = self.emit_expr(out, &term.bound.to_expr(), indent);
                let scaled = if term.multiplier != 1 {
                    let r = self.fun.gen_reg();
                    writeln!(
                        out,
                        "{}{} = mul i64 {}, {}",
                        indent, r, vr.name, term.multiplier
                    )
                    .ok();
                    r
                } else {
                    vr.name
                };
                let lhs = match &acc_reg {
                    Some(acc) => acc.clone(),
                    None => format!("{}", static_rows),
                };
                let r = self.fun.gen_reg();
                writeln!(out, "{}{} = add i64 {}, {}", indent, r, lhs, scaled).ok();
                acc_reg = Some(r);
            }
            let rows_base = acc_reg.unwrap_or_else(|| format!("{}", static_rows));
            let rows_reg = self.fun.gen_reg();
            writeln!(out, "{}{} = add i64 {}, 1", indent, rows_reg, rows_base).ok();
            // Allocate a heap buffer per member column of this base.
            let mut columns: Vec<(usize, String)> = self
                .ctx
                .heap_columns
                .iter()
                .filter(|(idx, _)| {
                    let slot_name = self
                        .ctx
                        .field_index_map
                        .iter()
                        .find(|(_, v)| **v == **idx)
                        .map(|(k, _)| k.clone())
                        .unwrap_or_default();
                    slot_name.starts_with(&format!("{}.", base))
                })
                .map(|(&idx, elem)| (idx, elem.clone()))
                .collect();
            columns.sort_by_key(|&(idx, _)| idx);
            for (idx, elem) in &columns {
                // bytes = rows * elem_size; store the malloc'd address in the
                // column slot (member access loads it and GEPs the row).
                let byte_size = llvm_type_byte_size(elem);
                let size_reg = if byte_size != 1 {
                    let r = self.fun.gen_reg();
                    writeln!(out, "{}{} = mul i64 {}, {}", indent, r, rows_reg, byte_size).ok();
                    r
                } else {
                    rows_reg.clone()
                };
                let raw = self.fun.gen_reg();
                writeln!(
                    out,
                    "{}{} = call ptr @malloc(i64 {})",
                    indent, raw, size_reg
                )
                .ok();
                let addr = self.fun.gen_reg();
                writeln!(out, "{}{} = ptrtoint ptr {} to i64", indent, addr, raw).ok();
                let slot = self.emit_state_gep(out, indent, "dp", "%state", *idx);
                writeln!(out, "{}store i64 {}, ptr {}", indent, addr, slot).ok();
            }
        }
    }
    pub(crate) fn emit_spawn_init(
        &mut self,
        out: &mut String,
        indent: &str,
        base: &str,
        args: &crate::backend::llvm::emit_expr::SpawnArgs<'_>,
        row_reg: &str,
    ) {
        // 2026-08-26 (async Phase D): port WIRING runs FIRST and INDEPENDENT
        // of any `op Init` — a ports-only obj (pure event bus) has no Init
        // member yet must still allocate/wire its event-slot columns.
        let (ports_in, ports_out) = self
            .ctx
            .obj_port_wiring
            .get(base)
            .cloned()
            .unwrap_or_default();
        if self.ctx.obj_ports_enabled {
            // 2026-08-26 (async Phase D): pool columns are `[capacity x T]`
            // ROWED arrays — wiring MUST go through emit_instance_column_row so
            // the event-slot id lands in THIS spawn's row (row_reg), not
            // element 0 of the column.
            for pname in &ports_out {
                let id = self.fun.gen_reg();
                let events_i = self.fun.gen_reg();
                writeln!(
                    out,
                    "{indent}{events_i} = ptrtoint ptr @__briev_events to i64"
                )
                .ok();
                // Ask whether the helper takes the state pointer; a stateless
                // definition takes one parameter and an unconditional
                // `ptr %state, ` passes an argument it never declared.
                let st = self.ctx.state_prefix("briev_event_alloc_impl");
                writeln!(
                    out,
                    "{indent}{id} = call i64 @briev_event_alloc_impl({st}i64 {events_i})"
                )
                .ok();
                let slot_idx = match self.ctx.field_index_map.get(&format!("{base}.{pname}")) {
                    Some(&i) => i,
                    None => continue,
                };
                let (row_ptr, _, _) = self.emit_instance_column_row(out, indent, slot_idx, row_reg);
                writeln!(out, "{indent}store i64 {id}, ptr {row_ptr}").ok();
            }
            for (i, pname) in ports_in.iter().enumerate() {
                if i < args.len() {
                    let vr = args.emit_arg(self, out, indent, i);
                    let val = self.adapt_to_i64(out, indent, &vr);
                    let slot_idx = match self.ctx.field_index_map.get(&format!("{base}.{pname}")) {
                        Some(&ix) => ix,
                        None => continue,
                    };
                    let (row_ptr, _, _) =
                        self.emit_instance_column_row(out, indent, slot_idx, row_reg);
                    writeln!(out, "{indent}store i64 {val}, ptr {row_ptr}").ok();
                }
            }
        }
        let defs = self
            .ctx
            .operator_defs
            .get(base)
            .cloned()
            .unwrap_or_default();
        let init_def = match defs.iter().find(|d| d.op == "Init") {
            Some(d) => d.clone(),
            None => return,
        };
        let fn_name = match init_def.impl_args.as_ref() {
            Some(crate::ast::PropertyValue::Identifier(s)) => s.clone(),
            _ => return,
        };
        let members = self.ctx.obj_members.get(base).cloned().unwrap_or_default();
        let member = members
            .iter()
            .find(|m| super::emit_expr::member_briev_name(m) == fn_name)
            .cloned();
        let Some(member) = member else {
            return;
        };
        let mut arg_regs: Vec<(String, Type)> = Vec::new();
        for i in 0..args.len() {
            let vr = args.emit_arg(self, out, indent, i);
            arg_regs.push((vr.name, vr.ty));
        }
        let out_tmp = self.fun.gen_reg();
        let recv_reg = crate::backend::llvm::TypedRegister {
            name: "0".to_string(),
            ty: Type::Custom(base.to_string()),
        };
        self.emit_member_body(
            out,
            &out_tmp,
            super::emit_expr::MemberInvocation {
                recv_reg: &recv_reg,
                type_name: base,
                member: &member,
                arg_regs: &arg_regs,
                prefix: Some((base.to_string(), row_reg.to_string())),
            },
            indent,
        );
    }
    /// 2026-08-09 (Phase 5): emit a `box`/`spill` spawn — the instance is its
    /// own heap allocation (NOT a pooled column row). A per-instance block
    /// sized to the base's member columns is malloc'd, the Init member runs
    /// against it (row 0 of the block), and the block address is the linear
    /// handle. Member access inttoptrs the handle + GEPs the member offset
    /// (emit_instance_column_row's boxed branch). Box and spill share this
    /// emission — the classification difference (spill may grow) is recorded
    /// in the analysis and drives future growable-buffer re-layout.
    pub(crate) fn emit_spawn_storage(
        &mut self,
        out: &mut String,
        indent: &str,
        base: &str,
        args: &crate::backend::llvm::emit_expr::SpawnArgs<'_>,
    ) -> crate::backend::llvm::TypedRegister {
        let mut members: Vec<(String, crate::ast::Type)> = Vec::new();
        if let Some(fields) = self.ctx.struct_types.get(base).cloned() {
            members = fields;
        }
        let mut total: u64 = 0;
        for (_mname, mty) in &members {
            total += crate::backend::llvm::types::type_size(mty, self.ctx.type_universe.as_ref());
        }
        let total = total.max(8);
        let raw = self.fun.gen_reg();
        writeln!(out, "{}{} = call ptr @malloc(i64 {})", indent, raw, total).ok();
        let addr = self.fun.gen_reg();
        writeln!(out, "{}{} = ptrtoint ptr {} to i64", indent, addr, raw).ok();
        // Run the Init member at the block's row 0.
        self.emit_spawn_init(out, indent, base, args, &addr);
        crate::backend::llvm::TypedRegister {
            name: addr,
            ty: Type::Custom(base.to_string()),
        }
    }

    /// 2026-07-31 (A8): monomorphize an applied obj type (`Stack<Int, 8>`):
    /// register the substituted slots + member bodies under a mono key
    /// (`Stack<Int, 8>`), so layout, self-slot offsets, and member dispatch
    /// use the concrete instance. Returns the mono key.
    pub(crate) fn ensure_mono(&mut self, base: &str, args: &[crate::ast::Type]) -> String {
        let key = format!(
            "{}<{}>",
            base,
            args.iter()
                .map(|t| format!("{}", t))
                .collect::<Vec<_>>()
                .join(", ")
        );
        if !self.ctx.struct_types.contains_key(&key) {
            let subst = self.mono_subst(base, args);
            let slots = self
                .ctx
                .struct_types
                .get(base)
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .map(|(n, ty)| (n, crate::typechecker::substitute_type(&ty, &subst)))
                .collect::<Vec<_>>();
            self.ctx.struct_types.insert(key.clone(), slots.clone());
            if let Some(members) = self.ctx.obj_members.get(base).cloned() {
                self.ctx.obj_members.insert(key.clone(), members.clone());
                // 2026-08-16 (Phase 3b): a GENERIC `coll struct` re-synthesizes
                // its op surface against the SUBSTITUTED slots — the generic
                // base's `data: T[N]` has an unresolved `Named("N",0)` dim, so
                // its scaffolded Count read a `len` slot (wrong for a fixed
                // coll: `%len` undefined). The mono key's `Int[4]` gives a
                // constant-N Count. Only rebuild the synthesized members that
                // depend on the resolved dim; keep user-declared members.
                if self.ctx.coll_storage.contains_key(base) {
                    let ftd = crate::ast::top::TypeDef {
                        name: base.to_string(),
                        type_params: vec![],
                        parent: None,
                        protocol: None,
                        traits: vec![],
                        bit_range: None,
                        span: None,
                        coll: true,
                        seq: false,
                        ports_in: Vec::new(),
                        ports_out: Vec::new(),
                        body: crate::ast::top::TypeDefBody {
                            slots: slots
                                .iter()
                                .map(|(n, ty)| crate::ast::top::TypeDefSlot {
                                    name: n.clone(),
                                    ty: ty.clone(),
                                    bit_range: None,
                                })
                                .collect(),
                            metadata: Default::default(),
                            pins: Vec::new(),
                            reference: None,
                            projections: vec![],
                            bindings: vec![],
                            operators: vec![],
                            op_bindings: vec![],
                            constraints: vec![],
                            members: vec![],
                            hold_laws: vec![],
                            modes: vec![],
                            span: None,
                        },
                    };
                    if let Some((seq_expr, elem_ty)) =
                        crate::backend::llvm::coll_scaffold::derive_sequence_member(
                            &ftd.body.slots,
                            &self.ctx.struct_types,
                        )
                    {
                        let storage = self.ctx.coll_storage.get(base).copied().unwrap_or(
                            crate::backend::llvm::coll_scaffold::CollStorage::InlineFixed,
                        );
                        let synth = crate::backend::llvm::coll_scaffold::synthesize_members(
                            &ftd, &seq_expr, elem_ty, storage,
                        );
                        // 2026-08-16 (Phase 3b): a `coll struct` has NO user
                        // members (StaticStruct body) — every member is
                        // scaffolded, so the mono set REPLACES the base copy
                        // (whose generic Count read a nonexistent `len` slot).
                        // A `coll obj` keeps its user members + merged synth.
                        let is_coll_struct = matches!(
                            self.ctx.coll_storage.get(base),
                            Some(crate::backend::llvm::coll_scaffold::CollStorage::InlineFixed)
                        );
                        let mut members = members;
                        if is_coll_struct {
                            members = synth;
                        } else {
                            // 2026-10-11 (mono member freshness): the base
                            // generic `List`'s scaffolded members were
                            // synthesized with the UNRESOLVED element param
                            // (`elem_ty = T`), while the mono re-synthesis
                            // carries the CONCRETE element type (`dyn Greeter`,
                            // `Big`). Merging by name skipped the mono
                            // re-synthesis whenever the base already had a
                            // same-name member, so element-type-directed
                            // lowering (parameter types, boxing, casts) ran
                            // against the stale `T` signatures. For a
                            // HeapGrowable coll the mono synth members REPLACE
                            // the base scaffolded ones (same name → replace);
                            // user-declared members are kept.
                            let growable =
                                matches!(
                                self.ctx.coll_storage.get(base),
                                Some(crate::backend::llvm::coll_scaffold::CollStorage::HeapGrowable)
                            );
                            for m in synth {
                                let m_name = crate::backend::llvm::emit_expr::member_briev_name(&m);
                                if growable {
                                    // Replace any existing member with the same
                                    // name (the base scaffolded one is stale for
                                    // the concrete element size).
                                    members.retain(|ex| {
                                        crate::backend::llvm::emit_expr::member_briev_name(ex)
                                            != m_name
                                    });
                                } else if members.iter().any(|ex| {
                                    crate::backend::llvm::emit_expr::member_briev_name(ex) == m_name
                                }) {
                                    continue;
                                }
                                members.push(m);
                            }
                        }
                        self.ctx.obj_members.insert(key.clone(), members);
                    }
                }
            }
        }
        key
    }

    /// 2026-07-31 (A8): the substitution map for an applied obj type —
    /// declared type params zipped with the concrete args.
    fn mono_subst(
        &self,
        base: &str,
        args: &[crate::ast::Type],
    ) -> std::collections::HashMap<String, crate::ast::Type> {
        let params = self
            .ctx
            .obj_type_params
            .get(base)
            .cloned()
            .unwrap_or_default();
        params.into_iter().zip(args.iter().cloned()).collect()
    }

    /// 2026-07-31 (A8): resolve an obj type name (Custom or Applied) to its
    /// registered struct key, monomorphizing on first use.
    /// 2026-08-07 (object instance pools): `Some(name)` when `name` is an
    /// unpacked obj instance (its Init was recorded) — its member bodies
    /// resolve bare member names against the prefixed top-level slots.
    /// 2026-08-28: extract the base obj name from a mono key.
    /// `"Stack<Int,8>"` → `"Stack"`, `"Stack"` → `"Stack"`.
    pub(crate) fn pool_base(mono_or_base: &str) -> &str {
        mono_or_base.split('<').next().unwrap_or(mono_or_base)
    }

    pub(crate) fn unpacked_instance_prefix(&self, name: &str) -> Option<(String, String)> {
        // 2026-08-28 (Phase 3): obj_instance_inits stores the MONO key
        // ("Stack<Int,8>") for struct lookups, but the PREFIX is the POOL
        // name — `{base}.{member}` slot keys, spawn_pools, and obj_members
        // are all keyed by the BASE. Normalize ONCE here (every prefix
        // consumer flows through this function); struct-lookup sites that
        // need the mono key read obj_instance_inits directly.
        // 2026-10-20 (obj-globals): each static instance has its OWN pool row
        // (pre-assigned in declaration order by build_field_index). The old
        // hardcoded "0" made every top-level instance of a base alias row 0.
        self.ctx.obj_instance_inits.get(name).map(|(base, _)| {
            let row = self
                .ctx
                .instance_rows
                .get(name)
                .cloned()
                .unwrap_or_else(|| "0".to_string());
            (Self::pool_base(base).to_string(), row)
        })
    }

    /// 2026-08-07 (instance pools): does a loop body contain an OBSERVABLE
    /// call (an observable intrinsic like Print#, an FFI, or an `out`-marked
    /// name)? Such loops must not be folded/unrolled by LLVM — the observable
    /// is a liveness root, and the countdown loop emitter attaches
    /// `!llvm.loop.disable_nonforced` for them.
    pub(super) fn loop_has_observable(&self, body: &[Statement]) -> bool {
        let observable = &self.ctx.observable_names;
        body.iter()
            .any(|s| Self::has_observable_stmt(s, observable))
    }

    fn has_observable_stmt(
        stmt: &Statement,
        observable: &std::collections::HashSet<String>,
    ) -> bool {
        match stmt {
            Statement::Let { expr: Some(e), .. }
            | Statement::Expression(e)
            | Statement::Term(Some(e))
            | Statement::Tail(e)
            | Statement::EndProgram(Some(e))
            | Statement::Gate(e)
            | Statement::Wait(e) => Self::has_observable_expr(e, observable),
            Statement::Assign(_, e) => Self::has_observable_expr(e, observable),
            Statement::Guarded(_, body) | Statement::Block(body) => body
                .iter()
                .any(|s| Self::has_observable_stmt(s, observable)),
            Statement::Foreach { list, body, .. } => {
                Self::has_observable_expr(list, observable)
                    || body
                        .iter()
                        .any(|s| Self::has_observable_stmt(s, observable))
            }
            _ => false,
        }
    }

    fn has_observable_expr(expr: &Expr, observable: &std::collections::HashSet<String>) -> bool {
        match expr {
            Expr::Call(name, args, _) => {
                !name.ends_with('#')
                    || crate::intrinsic_signatures::get_intrinsic_signature(name)
                        .map_or(false, |sig| sig.observable)
                    || observable.contains(name)
                    || args
                        .iter()
                        .any(|a| Self::has_observable_expr(a, observable))
            }
            Expr::MethodCall(recv, _, args, _) => {
                Self::has_observable_expr(recv, observable)
                    || args
                        .iter()
                        .any(|a| Self::has_observable_expr(a, observable))
            }
            Expr::BinaryOp(_, l, r) => {
                Self::has_observable_expr(l, observable) || Self::has_observable_expr(r, observable)
            }
            Expr::Index(o, _)
            | Expr::Field(o, _)
            | Expr::Cast(o, _)
            | Expr::IsType(o, _)
            | Expr::Consume(o)
            | Expr::Deref(o)
            | Expr::AddrOf(o) => Self::has_observable_expr(o, observable),
            Expr::List(args) | Expr::Tuple(args) => args
                .iter()
                .any(|a| Self::has_observable_expr(a, observable)),
            Expr::If(c, t, e) => {
                Self::has_observable_expr(c, observable)
                    || Self::has_observable_expr(t, observable)
                    || e.as_ref()
                        .map_or(false, |e| Self::has_observable_expr(e, observable))
            }
            Expr::Match(s, arms) => {
                Self::has_observable_expr(s, observable)
                    || arms
                        .iter()
                        .any(|a| Self::has_observable_expr(&a.body, observable))
            }
            _ => false,
        }
    }

    pub(crate) fn resolve_obj_key(&mut self, ty: &crate::ast::Type) -> Option<String> {
        match ty {
            crate::ast::Type::Custom(n) if self.ctx.struct_types.contains_key(n) => Some(n.clone()),
            crate::ast::Type::Applied(n, args) if self.ctx.struct_types.contains_key(n) => {
                let n = n.clone();
                let args = args.clone();
                Some(self.ensure_mono(&n, &args))
            }
            _ => None,
        }
    }

    /// 2026-08-01 (B4): tag_strings removed — a String is an untagged ptr to
    /// [len][bytes] under the bits model; no static-tag bit is ever set.
    /// Emit an init store for a FLOAT literal at the field slot's width —
    /// half (f16 RNE hex), float (native), double (native), or the legacy
    /// boxed-i64 dance for anything else. 2026-09-02 (plan
    /// fundamental-parent-membership): extracted from emit_field_init_value
    /// — the Neg arm duplicated this whole chain; the Float16 half arm made
    /// a third copy unjustifiable (rule 17). Undo: inline back.
    fn emit_float_literal_store(
        &mut self,
        out: &mut String,
        indent: &str,
        f: f64,
        slot: (&str, &str),
    ) {
        let (ty, gep) = slot;
        if ty == "half" {
            writeln!(
                out,
                "{}store half {}, ptr {}, align 2",
                indent,
                f32_to_f16_hex(f),
                gep
            )
            .ok();
            return;
        }
        if ty == "float" {
            let bits_reg = self.fun.gen_reg();
            writeln!(
                out,
                "{}{} = bitcast i32 {} to float",
                indent,
                bits_reg,
                float_to_llvm_hex(f)
            )
            .ok();
            writeln!(
                out,
                "{}store float {}, ptr {}, align 4",
                indent, bits_reg, gep
            )
            .ok();
            return;
        }
        if ty == "double" {
            // 2026-08-01: a Float64 field's slot is `double` — emit the
            // literal at double width. The old else-branch boxed the
            // FLOAT32 into the double slot (4 garbage low bytes →
            // corrupted values, e.g. 3.25 → 5.33e-315).
            let bits_reg = self.fun.gen_reg();
            writeln!(
                out,
                "{}{} = bitcast i64 {} to double",
                indent,
                bits_reg,
                float64_to_llvm_hex(f)
            )
            .ok();
            writeln!(
                out,
                "{}store double {}, ptr {}, align 8",
                indent, bits_reg, gep
            )
            .ok();
            return;
        }
        // Boxed fallback (legacy non-native float slots).
        let bits_reg = self.fun.gen_reg();
        writeln!(
            out,
            "{}{} = bitcast i32 {} to float",
            indent,
            bits_reg,
            float_to_llvm_hex(f)
        )
        .ok();
        let boxed = self.fun.gen_reg();
        writeln!(
            out,
            "{}{} = bitcast float {} to i32",
            indent, boxed, bits_reg
        )
        .ok();
        let zext = self.fun.gen_reg();
        writeln!(out, "{}{} = zext i32 {} to i64", indent, zext, boxed).ok();
        writeln!(
            out,
            "{}store i64 {}, ptr {}, align {}",
            indent,
            zext,
            gep,
            self.align_of("i64")
        )
        .ok();
    }

    fn emit_field_init_value(
        &mut self,
        out: &mut String,
        indent: &str,
        init_clone: Option<Expr>,
        ty: &str,
        gep: &str,
        idx: usize,
    ) {
        let mut field_reg = |suffix: &str| -> String { format!("%ip_{}{}", idx, suffix) };
        // 2026-06-20: Handle LiteralExpr::Float directly, matching Expr::Float arm above.
        // Without this, the catch-all boxes float to i64 and immediately unboxes it
        // back, producing dead IR. LLVM DCE would clean them, but they may cause
        // verifier errors if they cross adapt_to_i64 before DCE runs.
        match init_clone {
            Some(Expr::Decimal(n)) => {
                // 2026-08-10: store at the field's actual LLVM type. Flexible
                // Int/UInt slots are i{int_bits} (i32 on wasm32); the old
                // hardcoded `store i64` broke those slots. Exact ints and i64
                // (x86_64) are unchanged.
                // 2026-09-28 (usage-readiness): struct-typed fields (obj
                // instances like Stack) have LLVM types `[1 x ...]` /
                // `{ ... }` — a bare integer is invalid IR for those. The
                // `op Init` construction path normally handles these, but when
                // it falls through (no Init op, or the init value is a bare
                // Decimal), emit zeroinitializer for a zero value instead.
                if ty.starts_with('[') || ty.starts_with('{') {
                    if n == 0 {
                        self.emit_aggregate_zero_init(out, indent, ty, gep);
                    } else {
                        // Non-zero scalar into a struct slot: zero-init the
                        // struct, then store the scalar into the first element.
                        // This is the op-Init fallback — correct for the
                        // common `obj` layout { data, len }.
                        self.emit_aggregate_zero_init(out, indent, ty, gep);
                        let first = field_reg("f");
                        let inner = &ty[2..ty.len() - 1]; // strip `[N x ` and `]`
                        writeln!(
                            out,
                            "{}{} = getelementptr {}, ptr {}, i64 0",
                            indent, first, inner, gep
                        )
                        .ok();
                        writeln!(out, "{}store i64 {}, ptr {}", indent, n, first).ok();
                    }
                } else if is_float_llvm_type(ty) {
                    // 2026-11-26: an Int literal initializing a Float-typed
                    // slot must become a float constant; `store float 0` is
                    // invalid IR (BUGS.md 2026-11-06). Routes every floating
                    // width through the shared float-literal emitter — this
                    // supersedes the 2026-11-17 float/double-only fix ("class B
                    // survivor") and additionally emits a proper `half`.
                    self.emit_float_literal_store(out, indent, n as f64, (ty, gep));
                } else {
                    writeln!(
                        out,
                        "{}store {} {}, ptr {}, align {}",
                        indent,
                        ty,
                        n,
                        gep,
                        self.align_of(ty)
                    )
                    .ok();
                }
            }
            Some(Expr::Float(f)) => {
                self.emit_float_literal_store(out, indent, f, (ty, gep));
            }
            // 2026-07-14: Float and Float32 unified to Expr::Float(f64).
            // Negative values handled via Expr::UnaryOp(UnaryOpKind::Neg, Expr::Float(f)).
            Some(Expr::UnaryOp(crate::ast::UnaryOpKind::Neg, ref inner)) => match inner.as_ref() {
                Expr::Float(f) => {
                    self.emit_float_literal_store(out, indent, -*f, (ty, gep));
                }
                Expr::Decimal(n) => {
                    // 2026-11-26: the same literal/type rule as the positive
                    // Decimal arm — a negative Int literal into a Float slot
                    // is a float constant (`store float -0` is invalid IR),
                    // and a narrow Int slot needs its own width, not i64.
                    if is_float_llvm_type(ty) {
                        self.emit_float_literal_store(out, indent, -(*n as f64), (ty, gep));
                    } else {
                        writeln!(
                            out,
                            "{}store {} -{}, ptr {}, align {}",
                            indent,
                            ty,
                            n,
                            gep,
                            self.align_of(ty)
                        )
                        .ok();
                    }
                }
                _ => {
                    writeln!(
                        out,
                        "{}store i64 0, ptr {}, align {}",
                        indent,
                        gep,
                        self.align_of("i64")
                    )
                    .ok();
                }
            },
            Some(Expr::Bool(b)) => {
                let v = if b { "1" } else { "0" };
                writeln!(
                    out,
                    "{}store i8 {}, ptr {}, align {}",
                    indent,
                    v,
                    gep,
                    self.align_of("i8")
                )
                .ok();
            }
            Some(Expr::Quoted(s)) => {
                // 2026-07-14: Store string constant pointer (Quoted replaces LiteralExpr::String).
                // 2026-08-01 (B4): always the UNTAGGED store — a String value is
                // an untagged ptr to [len][bytes] (bits model); the SSO static-tag
                // (OR 1) path was retired (it misaligned the header for briev_str_eq).
                let s_str = String::from_utf8_lossy(&s);
                let si = self
                    .ctx
                    .string_constants
                    .iter()
                    .position(|x| x.as_str() == s_str)
                    .unwrap_or(0);
                let g = format!("@str.{}", si);
                let str_p = field_reg("s");
                writeln!(
                    out,
                    "{}{} = bitcast <{{ i64, [{} x i8] }}>* {} to ptr",
                    indent,
                    str_p,
                    s.len() + 1,
                    g
                )
                .ok();
                writeln!(
                    out,
                    "{}store i8* {}, ptr {}, align {}",
                    indent,
                    str_p,
                    gep,
                    self.align_of("i8*")
                )
                .ok();
            }
            Some(expr) => {
                let val_reg = self.emit_expr(out, &expr, indent);
                // 2026-07-19: Store with native type when possible. Skip
                // adapt_to_i64 boxing when the value's LLVM type matches the
                // field's LLVM type (float→"float", double→"double").
                // 2026-11-17 (class C1): the stamped type says i64 for a `Ptr`
                // value, but the register may hold a real pointer (a load from a
                // ptr-typed global). Trust the recorded width when there is one,
                // or the store writes `ptr` into an i64 slot.
                let val_ty = self
                    .fun
                    .value_llvm_ty
                    .get(&val_reg.name)
                    .cloned()
                    .unwrap_or_else(|| self.llvm_type(&val_reg.ty));
                if val_ty == *ty {
                    writeln!(
                        out,
                        "{}store {} {}, ptr {}, align {}",
                        indent,
                        ty,
                        val_reg.name,
                        gep,
                        self.align_of(ty)
                    )
                    .ok();
                } else {
                    let boxed = self.adapt_to_i64(out, indent, &val_reg);
                    writeln!(
                        out,
                        "{}store i64 {}, ptr {}, align {}",
                        indent,
                        boxed,
                        gep,
                        self.align_of("i64")
                    )
                    .ok();
                }
            }
            None => {
                if ty == "i8*" {
                    // 2026-06-29: Initialize uninitialized String fields to @str.0
                    // (empty string sentinel, untagged) instead of null.
                    // Must NOT add tag bit (OR 1) because all sentinel comparisons
                    // in trim/submit_input/handle_action check against the untagged
                    // @str.0 address. A tagged pointer would shift all struct
                    // field accesses by 1 byte, causing garbage reads and crashes.
                    let str_p = field_reg("s");
                    writeln!(
                        out,
                        "{}{} = bitcast <{{ i64, i64, [1 x i8] }}>* @str.0 to ptr",
                        indent, str_p
                    )
                    .ok();
                    writeln!(
                        out,
                        "{}store i8* {}, ptr {}, align {}",
                        indent,
                        str_p,
                        gep,
                        self.align_of("i8*")
                    )
                    .ok();
                } else if ty.starts_with('[') {
                    // 2026-07-31 (A4): array state fields initialize to
                    // zeroinitializer (`store [16 x float] 0` is invalid IR).
                    self.emit_aggregate_zero_init(out, indent, ty, gep);
                } else if matches!(ty, "float" | "double" | "half") {
                    // 2026-11-17 (defn-composite): `store float 0` is invalid IR
                    // — a float slot needs a floating constant ("integer/byte
                    // constant must have integer/byte type"). Every UNINITIALISED
                    // float state field (`let r: Float;`) takes this arm, so this
                    // was a hard compile failure for any program with one.
                    // Delegated to the literal emitter rather than a second
                    // hand-rolled hex path: the two must not be able to drift.
                    self.emit_float_literal_store(out, indent, 0.0, (ty, gep));
                } else {
                    writeln!(
                        out,
                        "{}store {} 0, ptr {}, align {}",
                        indent,
                        ty,
                        gep,
                        self.align_of(&ty)
                    )
                    .ok();
                }
            }
        }
    }

    pub(super) fn emit_init_state(&mut self, out: &mut String) {
        // 2026-10-06: clear locals at function entry — same stale-binding leak
        // as emit_persistent_cell_ticks (2026-06-28): let_bindings is shared
        // across emissions, so a top-level `let path` whose name collides with
        // an earlier defn's PARAMETER (router.bv `route_name(path: String)`)
        // resolved to that defn's prologue register `%ac0` — an undefined
        // value in @init_state (llc: "use of undefined value '%ac0'").
        self.fun.clear_locals();
        writeln!(
            out,
            "define void @init_state({}) local_unnamed_addr #0 {{",
            self.ctx.state_ptr_param
        )
        .ok();
        writeln!(out, "  entry:").ok();
        let mut fields: Vec<(String, usize, String)> = self
            .ctx
            .field_index_map
            .iter()
            .map(|(name, &idx)| (name.clone(), idx, self.ctx.field_types[idx].clone()))
            .collect();
        fields.sort_by_key(|&(_, idx, _)| idx);
        for (name, idx, ty) in fields {
            // 2026-07-20: Intentionally hand-rolled — register name %ip_{idx} is referenced by
            // emit_field_init_value below which passes %ip_{idx} to ringbuf init codegen.
            let p = format!("%ip_{}", idx);
            writeln!(
                out,
                "  {} = getelementptr inbounds %State, ptr %state, i32 0, i32 {}",
                p, idx
            )
            .ok();
            let init_clone = self
                .ctx
                .field_initializers
                .get(&name)
                .and_then(|e| e.clone());
            // 2026-07-31 (A7): `op Init: init(#Lh, #Rh)` construction — a
            // struct-typed field initialized from a value is built by calling
            // the Init member (self-bound) instead of storing the raw value.
            if self.emit_init_op_construction(out, "  ", &name, idx, init_clone.as_ref()) {
                continue;
            }
            // 2026-07-31: Phase 3 (§8.5-E4) — the ringbuf-init detection branch
            // (always-false stub after insert_at removal) is deleted. A
            // bracket-list initializer falls through to emit_field_init_value
            // as before.
            self.emit_field_init_value(out, "  ", init_clone, &ty, &p, idx);
        }
        // 2026-08-07 (object instance pools): run the unpacked instances'
        // Init members against their prefixed slots.
        // 2026-11-05 (house rule §4): HashMap iteration order varies with the
        // per-process SipHash seed. Two object instances' Init blocks could
        // swap across runs/modes, drifting every GEP index in init_state.
        // Sort by instance name for deterministic emission.
        let mut instance_inits: Vec<(String, String, Expr)> = self
            .ctx
            .obj_instance_inits
            .iter()
            .map(|(n, (b, e))| (n.clone(), b.clone(), e.clone()))
            .collect();
        instance_inits.sort_by(|a, b| a.0.cmp(&b.0));
        for init in &instance_inits {
            self.emit_instance_init(out, "  ", init);
        }
        let mmio_inits: Vec<(u64, Expr)> = {
            let mut v = Vec::new();
            for (name, &addr) in &self.ctx.mmio_fields {
                if let Some(Some(expr)) = self.ctx.mmio_initializers.get(name).cloned() {
                    v.push((addr, expr.clone()));
                }
            }
            v
        };
        for (addr, expr) in mmio_inits {
            let p = format!("%mio{}", self.fun.txn_counter);
            self.fun.txn_counter += 1;
            self.emit_inttoptr(out, "  ", &p, &addr.to_string());
            let val_reg = self.emit_expr(out, &expr, "  ");
            writeln!(out, "  store volatile i64 {}, ptr {}, align 1", val_reg, p).ok();
        }
        // 2026-08-09 (init kind, Phase 2): seed runtime-seeded invariants here,
        // after state-field init stores and before any node fires.
        self.emit_init_seeding_stores(out, "  ");
        writeln!(out, "  ret void").ok();
        writeln!(out, "}}").ok();
    }

    /// Emit field initialization stores inline in the current function (no function call).
    /// Same logic as emit_init_state but stores are emitted directly, not wrapped in a
    /// separate @init_state function. This prevents the %state alloca from escaping to
    /// init_state, enabling LLVM's SROA to decompose the %State struct.
    ///
    /// WHY inline instead of a separate @init_state call:
    ///   If %state alloca is passed to an external @init_state function, LLVM must
    ///   conservatively assume the call writes to ALL of %State, making SROA analysis
    ///   impossible — the struct stays as one opaque alloca. By inlining the stores,
    ///   every field store is a direct GEP+store that SROA can scalarize and GVN can
    ///   eliminate. This is critical for embedded targets where %State must decompose
    ///   into scalar registers to eliminate the stack alloca entirely.
    ///
    /// WHY every field gets explicit initial values (including zero-initialized ones):
    ///   LLVM's SROA will not promote an alloca to SSA registers if any field is
    ///   undef or has a non-GEP use. Dead fields still need explicit initializers so
    ///   SROA can see every field's lifetime. Zero-initialized fields are store i64 0
    ///   / i8* null explicitly — without these, the field is undef and LLVM may
    ///   introduce poison which inhibits downstream optimizations like load elimination.
    pub(super) fn emit_inline_init_stores(&mut self, out: &mut String, state_ptr: &str) {
        let indent = if state_ptr == "%state" { "  " } else { "" };
        let mut fields: Vec<(String, usize, String)> = self
            .ctx
            .field_index_map
            .iter()
            .map(|(name, &idx)| (name.clone(), idx, self.ctx.field_types[idx].clone()))
            .collect();
        fields.sort_by_key(|&(_, idx, _)| idx);
        for (name, idx, _ty) in &fields {
            let gep_reg = self.emit_state_gep(out, indent, "ip", "%state", *idx);
            let init_clone = self
                .ctx
                .field_initializers
                .get(name)
                .and_then(|e| e.clone());
            let ty = self.ctx.field_types[*idx].clone();
            // 2026-08-01 (A9b): the `op Init` construction must also run for the
            // countdown's inline init stores — otherwise a struct-typed field
            // (`let queue: RingBuffer<Int> = 0`) stores 0 instead of the
            // instance address, and the countdown's member-call body dereferences
            // a null handle. Mirrors emit_init_state's A7 dispatch.
            if self.emit_init_op_construction(out, indent, name, *idx, init_clone.as_ref()) {
                continue;
            }
            // 2026-07-31: Phase 3 (§8.5-E4) — always-false ringbuf-init branch
            // deleted; bracket-list initializers go through emit_field_init_value.
            self.emit_field_init_value(out, indent, init_clone, &ty, &gep_reg, *idx);
        }
        // 2026-08-07 (object instance pools): allocate the DEPENDENT pools'
        // heap buffers here — AFTER the field-init stores (the runtime bound
        // fields like `N` are readable) and BEFORE the static instance inits
        // (row 0 lives at the buffer start, so it must exist first).
        self.emit_dependent_pool_buffers(out, indent);
        // 2026-08-07 (object instance pools): the unpacked instances' Init
        // members run here too (the reactor uses the inline init stores, not
        // @init_state).
        // 2026-11-05 (house rule §4): same deterministic order as
        // emit_init_state — HashMap iteration would swap instances' Init
        // blocks across runs/processes and drift every GEP in this function.
        let mut instance_inits: Vec<(String, String, Expr)> = self
            .ctx
            .obj_instance_inits
            .iter()
            .map(|(n, (b, e))| (n.clone(), b.clone(), e.clone()))
            .collect();
        instance_inits.sort_by(|a, b| a.0.cmp(&b.0));
        for init in &instance_inits {
            self.emit_instance_init(out, indent, init);
        }
        // Initialize cache slots for LazyCached fields: cache_value = 0, valid_flag = 0
        // 2026-07-19: Sorted for deterministic IR.
        let mut sorted_cache: Vec<&String> = self.ctx.cache_slots.keys().collect();
        sorted_cache.sort();
        for _field_name in &sorted_cache {
            let targets = &self.ctx.cache_slots[*_field_name];
            let mut sorted_targets: Vec<&String> = targets.keys().collect();
            sorted_targets.sort();
            for _target_name in &sorted_targets {
                let &(cache_idx, valid_idx) = &targets[*_target_name];
                // 2026-07-20: Intentionally hand-rolled — uses parameterized state_ptr (not %state).
                let cp = format!("%icp_{}", cache_idx);
                writeln!(
                    out,
                    "{}{} = getelementptr inbounds %State, ptr {}, i32 0, i32 {}",
                    indent, cp, state_ptr, cache_idx
                )
                .ok();
                writeln!(
                    out,
                    "{}store i64 0, ptr {}, align {}",
                    indent,
                    cp,
                    self.align_of("i64")
                )
                .ok();
                let vp = format!("%ivp_{}", valid_idx);
                writeln!(
                    out,
                    "{}{} = getelementptr inbounds %State, ptr {}, i32 0, i32 {}",
                    indent, vp, state_ptr, valid_idx
                )
                .ok();
                writeln!(
                    out,
                    "{}store i8 0, ptr {}, align {}",
                    indent,
                    vp,
                    self.align_of("i8")
                )
                .ok();
            }
        }
        // 2026-08-09 (init kind, Phase 2): seed runtime-seeded invariants here,
        // after the field-init stores (a body may read state) and before any
        // node fires — mirrors emit_init_state for the inline-SROA path.
        self.emit_init_seeding_stores(out, indent);
        // 2026-10-21 (pointer provenance): after the state fields are
        // initialized, seed the Ptr-field cache. This is the main()/inline
        // equivalent of the defn/txn entry preload; without it, repeated
        // calls in a folded loop inttoptr separate loads of the same field.
        self.preload_state_ptr_fields(out);
    }

    /// 2026-08-09 (init kind, Phase 2): seed every runtime-seeded invariant by
    /// evaluating its value expr (or running its body statements once) and
    /// storing the result to its mutable global. Runs in the pre-reactor phase
    /// — after state-field init stores (a body may read state fields) and
    /// before any node fires. Reads of the seeded globals then load the value;
    /// nothing writes them again (the typechecker + interpreter enforce that).
    pub(super) fn emit_init_seeding_stores(&mut self, out: &mut String, indent: &str) {
        let mut sorted_inits: Vec<String> = self.ctx.inits.keys().cloned().collect();
        sorted_inits.sort();
        for name in &sorted_inits {
            let init = self.ctx.inits[name].clone();
            let llvm_ty = protocol_llvm_type(&init.ty, self.ctx.type_universe.as_ref());
            if let Some(value) = &init.value {
                let reg = self.emit_expr(out, value, indent);
                // 2026-10-08 (stabilise-for-use T1, Phase 5c): a top-level
                // `let g: dyn Trait = Concrete { .. }` seeds through the init
                // path (not emit_statement's Let arm), so the dyn coercion +
                // concrete-type recording must happen here too. The A5 rule
                // re-types the binding to `dyn Trait`, erasing the concrete.
                let reg = if matches!(init.ty, crate::ast::Type::Dyn(_)) {
                    let concrete = match &reg.ty {
                        crate::ast::Type::Custom(n) | crate::ast::Type::Applied(n, _) => n.clone(),
                        other => panic!(
                            "dyn coercion (top-level let): RHS type {:?} is not a concrete struct/obj",
                            other
                        ),
                    };
                    let trait_name = match &init.ty {
                        crate::ast::Type::Dyn(inner) => match inner.as_ref() {
                            crate::ast::Type::Custom(n) => n.clone(),
                            other => panic!(
                                "dyn <...>: inner trait type {:?} is not a named trait",
                                other
                            ),
                        },
                        _ => unreachable!(),
                    };
                    self.ctx
                        .dyn_concrete_of
                        .insert(name.clone(), concrete.clone());
                    let tag = self
                        .ctx
                        .dyn_concrete_tag_of
                        .get(&format!("{trait_name}::{concrete}"))
                        .copied()
                        .unwrap_or(0);
                    self.ctx.dyn_concrete_tag_of.insert(name.clone(), tag);
                    self.coerce_to_dyn(out, indent, &reg.name, &trait_name, &concrete, tag, indent)
                } else {
                    reg
                };
                // 2026-11-24 (BUGS.md wasm32 width class): box a handle at this
                // publish boundary rather than storing the SSA width verbatim.
                let published = self.box_plain_global_value(out, indent, name, &reg.name, &llvm_ty);
                writeln!(
                    out,
                    "{}store {} {}, ptr @{}, align 8",
                    indent, llvm_ty, published, name
                )
                .ok();
            } else {
                self.emit_init_seeding_body(out, indent, name, &init);
            }
        }
        // 2026-10-20 (obj-globals): seed POOLED INSTANCES whose initializer is
        // a runtime value. A literal initializer (`= 0`) leaves the
        // zero-initialized pool columns as-is; anything else (a constructor or
        // a member call producing an instance VALUE) is evaluated once here
        // and its members are SPLIT into the instance's own pool row. Before
        // this, `obj_instance_inits` was recorded but never seeded, so every
        // top-level obj binding's columns stayed zero (`b.len` read 0 and
        // passing the instance boxed a null pointer). Sorted for deterministic
        // IR; a binding's initializer may reference earlier bindings (b1 =
        // b0.put_u8(...)), which is why instances seed before plain lets.
        let mut sorted_instances: Vec<String> =
            self.ctx.obj_instance_inits.keys().cloned().collect();
        sorted_instances.sort();
        for name in &sorted_instances {
            let (_, init) = self.ctx.obj_instance_inits[name].clone();
            // Only an OBJECT-VALUED initializer seeds member columns: a
            // constructor (`buf_new(16)`) or a member call (`b.put_u8(0)`).
            // A literal leaves the zero-initialized pools as-is; an
            // identifier/bound expression is the DEPENDENT-POOL CAPACITY form
            // (`let m: HashMap<Int, Int> = N`) — treating N as a box handle
            // would inttoptr a capacity (invalid IR) and destroy the pool
            // leaves the dependent-pool path to size its heap columns.
            let object_valued = matches!(
                &init,
                Expr::Call(..) | Expr::MethodCall(..) | Expr::StructLiteral { .. }
            );
            if !object_valued {
                continue;
            }
            let val = self.emit_expr(out, &init, indent);
            self.emit_instance_seed_from_value(out, indent, name, &val);
        }

        // 2026-10-17 (plain storage): seed plain lets whose initializer is a
        // NON-LITERAL expression (literals fold into the module-scope
        // declaration — a runtime store for them is dead weight AND defeats
        // %State promotion; see the emission note in mod.rs). Same phase as
        // the `init` invariants. Sorted for deterministic IR.
        let mut sorted_plain: Vec<String> = self.ctx.plain_global_types.keys().cloned().collect();
        sorted_plain.sort();
        for name in &sorted_plain {
            let (ty, init) = self.ctx.plain_global_types[name].clone();
            let is_literal = matches!(
                &init,
                Some(Expr::Decimal(_)) | Some(Expr::Float(_)) | Some(Expr::Bool(_))
            );
            if let Some(value) = &init {
                if is_literal {
                    continue;
                }
                let reg = self.emit_expr(out, value, indent);
                let llvm_ty = self.plain_global_llvm_type(&ty);
                // 2026-11-24 (BUGS.md wasm32 width class): a handle initializer
                // is target-width in SSA — box it for the i64 slot.
                let stored = self.box_plain_global_value(out, indent, name, &reg.name, &llvm_ty);
                writeln!(
                    out,
                    "{}store {} {}, ptr @{}, align 8",
                    indent, llvm_ty, stored, name
                )
                .ok();
            }
        }
    }

    /// 2026-10-20 (obj-globals): split an instance VALUE (an i64 box handle
    /// from a constructor/member call) into the bound instance's pool row.
    /// The box stores every member as an i64 word (box_pooled_instance_value);
    /// each word is converted back to the member's native type and stored in
    /// that member's column at the instance's row. Nested-array columns are
    /// skipped (a single word cannot materialize them; they stay zero).
    pub(super) fn emit_instance_seed_from_value(
        &mut self,
        out: &mut String,
        indent: &str,
        name: &str,
        val: &TypedRegister,
    ) -> bool {
        let Some((mono, _)) = self.ctx.obj_instance_inits.get(name).cloned() else {
            return false;
        };
        let mono = mono.as_str();
        let base = Self::pool_base(mono).to_string();
        // 2026-10-20 (obj-globals): NOT every non-literal instance initializer
        // is an instance VALUE. A DEPENDENT pool (`let m: HashMap<Int, Int> =
        // N`) uses the initializer as a CAPACITY bound and seeds its heap
        // columns through the dependent-pool path; a BOXED/spawn base stores a
        // handle. Splitting members from those would inttoptr a capacity as a
        // box (invalid IR). Only value-initialized pooled instances seed here.
        if self.ctx.dependent_pools.contains_key(&base)
            || self.ctx.boxed_offsets.contains_key(&base)
        {
            return false;
        }
        let fields = self.ctx.struct_types.get(mono).cloned().unwrap_or_default();
        let row = self
            .ctx
            .instance_rows
            .get(name)
            .cloned()
            .unwrap_or_else(|| "0".to_string());
        // 2026-10-23 (wasm32 obj-init): an obj VALUE handle is pointer-sized
        // (`i32` on wasm32), and a struct literal stores members at their
        // NATIVE LLVM types. The old path forced the handle and every member
        // read through i64, which read past 4-byte pointer slots on wasm32.
        let hw = format!("i{}", self.ctx.int_bits);
        let handle = self.ensure_typed_value(
            out,
            indent,
            &hw,
            &val.name,
            Some(val.ty.clone()),
            self.ctx.type_universe.clone().as_ref(),
        );
        let hp = self.fun.gen_reg();
        writeln!(out, "{}{} = inttoptr {} {} to ptr", indent, hp, hw, handle).ok();
        for (fname, fty) in fields {
            let slot = format!("{}.{}", base, fname);
            let Some(&idx) = self.ctx.field_index_map.get(&slot) else {
                continue;
            };
            // A pool column's type is the ARRAY (`[N x ...]`) — that is
            // expected. Skip only a member whose OWN type is an array: one
            // boxed word cannot materialize it (such members stay zero).
            if matches!(fty, Type::Vector(_, _)) {
                continue;
            }
            let off = self.lookup_field_offset(mono, &fname);
            let gep = self.fun.gen_reg();
            writeln!(
                out,
                "{}{} = getelementptr i8, ptr {}, i64 {}",
                indent, gep, hp, off
            )
            .ok();
            let slot_ty = self.llvm_type(&fty);
            let native = self.fun.gen_reg();
            writeln!(out, "{}{} = load {}, ptr {}", indent, native, slot_ty, gep).ok();
            let native_reg = TypedRegister {
                name: native.clone(),
                ty: fty.clone(),
            };
            let (row_p, _ty, load_ty) = self.emit_instance_column_row(out, indent, idx, &row);
            // The column's element type is not necessarily the member's
            // protocol type: pooled state columns carry i64 WORDS, so a
            // ptr-typed member (String/Data) needs a ptrtoint; boxed bases may
            // expose native types and need no conversion. (`ensure_typed_value`
            // deliberately passes ptr-typed values through unchanged, so the
            // word path is explicit here.)
            let native_ty = slot_ty;
            let store_val = match () {
                _ if native_ty == load_ty => native,
                _ if load_ty == "i64" => self.adapt_to_i64(out, indent, &native_reg),
                _ => {
                    let universe = self.ctx.type_universe.clone();
                    self.ensure_typed_value(
                        out,
                        indent,
                        &load_ty,
                        &native,
                        Some(fty.clone()),
                        universe.as_ref(),
                    )
                }
            };
            writeln!(
                out,
                "{}store {} {}, ptr {}",
                indent, load_ty, store_val, row_p
            )
            .ok();
        }
        true
    }

    /// Emit a body-form init's seeding statements once, storing the yielded
    /// value to the init's global. A `term <expr>` yields the value (emit_expr
    /// directly — the txn-flavored Term arm emits ret/branch, which has no
    /// meaning in the pre-reactor seeding phase); otherwise the last
    /// statement's value is used.
    fn emit_init_seeding_body(
        &mut self,
        out: &mut String,
        indent: &str,
        name: &str,
        init: &crate::ast::top::InitDecl,
    ) {
        let llvm_ty = protocol_llvm_type(&init.ty, self.ctx.type_universe.as_ref());
        let mut last = "".to_string();
        for stmt in &init.body {
            match stmt {
                crate::ast::Statement::Term(Some(expr)) | crate::ast::Statement::Tail(expr) => {
                    let reg = self.emit_expr(out, expr, indent);
                    last = reg.name;
                    break;
                }
                crate::ast::Statement::Term(None) => break,
                _ => {
                    let reg =
                        crate::backend::llvm::emit_stmt::emit_statement(self, out, stmt, indent);
                    last = reg.name;
                }
            }
        }
        if !last.is_empty() {
            // 2026-11-24 (BUGS.md wasm32 width class): the body's result may be
            // a target-width handle; box it for the i64 slot.
            let published = self.box_plain_global_value(out, indent, name, &last, &llvm_ty);
            writeln!(
                out,
                "{}store {} {}, ptr @{}, align 8",
                indent, llvm_ty, published, name
            )
            .ok();
        }
    }

    // ── Parameter Boxing ──────────────────────────────────────────
    //
    // 2026-07-01: Box a function parameter from its native LLVM type to i64
    // using the universe-declared box_op intrinsic. This is called at function
    // entry for parameters whose declared LLVM type differs from i64.
    //
    // Why this exists: Function parameters arrive in their native LLVM type
    // (e.g., i32 for Char, i8 for Bool). We widen them to i64 for uniform SSA
    // register storage. The boxing intrinsic (box_op) from the TypeUniverse
    // tells us exactly which LLVM operation to emit — no more hardcoded
    // Type::char_()/Bool/String/Float match arms.
    //
    // This mirrors adapt_via_box_op in emit_stmt.rs but operates on raw
    // parameter registers rather than TypedRegister SSA values. The key
    // difference: adapt_via_box_op handles already-boxed SSA values (no-op
    // for Char since Char SSA values are always i64), while this method
    // handles native-type parameters that need the initial boxing.
    //
    fn emit_box_param(
        &mut self,
        out: &mut String,
        indent: &str,
        result: &str,
        raw: &str,
        box_op: &str,
    ) {
        match box_op {
            // Bool: zext i8 → i64 (Bool parameters arrive as i8)
            "zext.i1.to.i64#" => {
                writeln!(out, "{}{} = zext i8 {} to i64", indent, result, raw).ok();
            }
            // Char / UInt32: zext i32 → i64 (native i32 widened to boxed i64)
            "zext.i32.to.i64#" => {
                writeln!(out, "{}{} = zext i32 {} to i64", indent, result, raw).ok();
            }
            // String/Data: ptrtoint ptr → i64 (native pointer to boxed integer)
            "ptrtoint#" => {
                writeln!(out, "{}{} = ptrtoint ptr {} to i64", indent, result, raw).ok();
            }
            // Float: bitcast f32→i32 then zext i32→i64.
            // Also cache the native float register so ensure_float_reg can
            // recover the native float from the boxed i64 later.
            "bitcast.f32.to.i64#" => {
                let m = format!("%ai{}", self.fun.txn_counter);
                self.fun.txn_counter += 1;
                writeln!(out, "{}{} = bitcast float {} to i32", indent, m, raw).ok();
                writeln!(out, "{}{} = zext i32 {} to i64", indent, result, m).ok();
                self.fun
                    .reg_float_cache
                    .insert(result.to_string(), raw.to_string());
            }
            // Float64: bitcast double→i64 (same width, direct bitcast).
            // Cache the native double register for downstream unboxing.
            "bitcast.f64.to.i64#" => {
                writeln!(out, "{}{} = bitcast double {} to i64", indent, result, raw).ok();
                self.fun
                    .reg_float_cache
                    .insert(result.to_string(), raw.to_string());
            }
            // Signed fixed-width: sext i8/i16/i32 to i64
            op if op.starts_with("sext.") => {
                let llvm_ty = match op {
                    "sext.i8.to.i64#" => "i8",
                    "sext.i16.to.i64#" => "i16",
                    _ => "i32",
                };
                writeln!(
                    out,
                    "{}{} = sext {} {} to i64",
                    indent, result, llvm_ty, raw
                )
                .ok();
            }
            // Unsigned fixed-width: zext i8/i16 to i64
            op if op.starts_with("zext.")
                && op != "zext.i1.to.i64#"
                && op != "zext.i32.to.i64#" =>
            {
                let llvm_ty = match op {
                    "zext.i8.to.i64#" => "i8",
                    "zext.i16.to.i64#" => "i16",
                    _ => "i32",
                };
                writeln!(
                    out,
                    "{}{} = zext {} {} to i64",
                    indent, result, llvm_ty, raw
                )
                .ok();
            }
            // Unknown box_op — the parameter stays in its native LLVM type
            // (e.g., Native storage types like raw structs). No conversion.
            _ => {}
        }
    }

    /// 2026-10-21 (P2-1 InlineLocal): find local enum constructor bindings
    /// whose sole use is a local match/tag/payload consumer. Conservative:
    /// exactly one use, constructor initializer, same function.
    fn find_inline_enum_lets(&self, d: &crate::ast::Definition) -> Vec<String> {
        use crate::ast::visit::walk_stmts;
        let mut out = Vec::new();
        for stmt in &d.body {
            let crate::ast::Statement::Let {
                name,
                expr: Some(init),
                ..
            } = stmt
            else {
                continue;
            };
            let is_ctor = match init {
                crate::ast::Expr::Call(n, _, _) => self.enum_variant_ctor(n).is_some(),
                crate::ast::Expr::Field(_, n) => self.enum_variant_ctor(n).is_some(),
                _ => false,
            };
            if !is_ctor {
                continue;
            }
            let mut uses = 0usize;
            walk_stmts(&d.body, &mut |e| {
                if matches!(e, crate::ast::Expr::Identifier(n) if n == name) {
                    uses += 1;
                }
            });
            if uses != 1 {
                continue;
            }
            let mut allowed = false;
            walk_stmts(&d.body, &mut |e| match e {
                crate::ast::Expr::Match(scrut, _) if matches!(scrut.as_ref(), crate::ast::Expr::Identifier(n) if n == name) =>
                {
                    allowed = true;
                }
                crate::ast::Expr::Call(fn_name, args, _)
                    if matches!(
                        fn_name.as_str(),
                        "is_ok" | "is_err" | "unwrap" | "unwrap_err"
                    ) && args.len() == 1
                        && matches!(&args[0], crate::ast::Expr::Identifier(n) if n == name) =>
                {
                    allowed = true;
                }
                _ => {}
            });
            if allowed {
                out.push(name.clone());
            }
        }
        out
    }

    /// Count every AST call to a defn that returns through a hidden sret
    /// slot. Entry allocas are emitted for this many sites per callee and
    /// consumed in emission order, so a call inside a loop reuses its static
    /// slot instead of subtracting from the wasm stack pointer each iteration.
    fn sret_call_site_counts(&self, body: &[crate::ast::Statement]) -> Vec<(String, usize)> {
        use crate::ast::visit::walk_stmts;
        let mut counts: std::collections::BTreeMap<String, usize> =
            std::collections::BTreeMap::new();
        walk_stmts(body, &mut |expr| {
            if let crate::ast::Expr::Call(callee, _, _) = expr {
                if self.ctx.defn_sret.contains(callee) || self.ctx.defn_object_sret.contains(callee)
                {
                    *counts.entry(callee.clone()).or_default() += 1;
                }
            }
        });
        counts.into_iter().collect()
    }

    /// Hoist every sret call-site result slot into the entry block. An alloca
    /// inside a loop lowers to a wasm `global.get 0; i32.const -N; global.set
    /// 0` per iteration and exhausts the 64 KiB stack (GAP-08); loop-carried
    /// stack pointers must not ratchet. This is shared by defn, callable-txn,
    /// reactive-txn, and fused body emitters through `emit_body_prologue`.
    fn allocate_sret_entry_slots(&mut self, out: &mut String, body: &[crate::ast::Statement]) {
        for (callee, count) in self.sret_call_site_counts(body) {
            let mut slots = Vec::with_capacity(count);
            for _ in 0..count {
                let slot = self.fun.next_reg_with_prefix("esrt");
                if self.ctx.defn_sret.contains(&callee) {
                    let words = self.enum_image_words_for_defn(&callee);
                    writeln!(
                        out,
                        "  {} = alloca {}, {} {}",
                        slot, BOXED_WORD, BOXED_WORD, words
                    )
                    .ok();
                } else {
                    let bytes = self.object_image_bytes_for_defn(&callee);
                    writeln!(out, "  {} = alloca i8, {} {}", slot, BOXED_WORD, bytes).ok();
                }
                slots.push(slot);
            }
            self.fun.sret_entry_slots.insert(callee.clone(), slots);
            self.fun.sret_entry_next.insert(callee, 0);
        }
    }

    /// Take the next preallocated entry-block sret slot for `callee`.
    pub(super) fn take_sret_entry_slot(&mut self, callee: &str) -> Option<String> {
        let next = self.fun.sret_entry_next.get(callee).copied().unwrap_or(0);
        let slot = self
            .fun
            .sret_entry_slots
            .get(callee)
            .and_then(|slots| slots.get(next))
            .cloned()?;
        self.fun
            .sret_entry_next
            .insert(callee.to_string(), next + 1);
        Some(slot)
    }

    /// 2026-10-21 (P2-1 ReturnedSmall): find local `let r = enum_call(...)`
    /// bindings where the callee takes the hidden sret slot and every use of
    /// `r` is a local match/tag/payload consumer.
    fn find_sret_call_lets(&self, d: &crate::ast::Definition) -> Vec<(String, String)> {
        use crate::ast::visit::walk_stmts;
        let mut out = Vec::new();
        for stmt in &d.body {
            let crate::ast::Statement::Let {
                name,
                expr: Some(init),
                ..
            } = stmt
            else {
                continue;
            };
            let crate::ast::Expr::Call(callee, _, _) = init else {
                continue;
            };
            if !self.ctx.defn_sret.contains(callee) {
                continue;
            }
            let mut uses = 0usize;
            let mut allowed = 0usize;
            walk_stmts(&d.body, &mut |e| match e {
                crate::ast::Expr::Identifier(n) if n == name => uses += 1,
                crate::ast::Expr::Match(scrut, _) if matches!(scrut.as_ref(), crate::ast::Expr::Identifier(n) if n == name) =>
                {
                    uses += 1;
                    allowed += 1;
                }
                crate::ast::Expr::Call(fn_name, args, _)
                    if matches!(
                        fn_name.as_str(),
                        "is_ok" | "is_err" | "unwrap" | "unwrap_err"
                    ) && args
                        .iter()
                        .any(|a| matches!(a, crate::ast::Expr::Identifier(n) if n == name)) =>
                {
                    // Count each occurrence below via the Identifier arm; this
                    // only marks the call context as allowed.
                }
                _ => {}
            });
            // The walker counts the identifier inside match scrutinees and
            // ordinary identifier leaves exactly once. Recount allowed call
            // arguments separately because walk_expr visits the call and the
            // identifier child.
            let mut allowed_calls = 0usize;
            walk_stmts(&d.body, &mut |e| {
                if let crate::ast::Expr::Call(fn_name, args, _) = e {
                    if matches!(
                        fn_name.as_str(),
                        "is_ok" | "is_err" | "unwrap" | "unwrap_err"
                    ) {
                        allowed_calls += args
                            .iter()
                            .filter(|a| matches!(a, crate::ast::Expr::Identifier(n) if n == name))
                            .count();
                    }
                }
            });
            if uses > 0 && allowed + allowed_calls == uses {
                out.push((name.clone(), callee.clone()));
            }
        }
        out
    }

    fn definition_ret_abi_ty(&self, d: &crate::ast::Definition) -> String {
        let has_ret = d.output_type.is_some() || !d.outputs.is_empty();
        if !has_ret {
            return "void".to_string();
        }
        d.output_type
            .as_ref()
            .and_then(|ot| match ot {
                crate::ast::OutputType::Single(ty) => Some(self.llvm_ret_abi_type(ty)),
                _ => None,
            })
            .unwrap_or_else(|| "i64".to_string())
    }

    // The executable entry owns @main. Briev defns keep source names for
    // type and ABI queries and use a separate symbol for emission.
    pub(super) fn definition_symbol<'a>(&self, name: &'a str) -> &'a str {
        if name == "main" && !self.ctx.is_shared_lib && self.ctx.defn_needs_state.contains_key(name)
        {
            "__briev.script.main"
        } else {
            name
        }
    }

    pub(super) fn emit_definition(&mut self, out: &mut String, spec: DefinitionEmitSpec<'_>) {
        // 2026-11-25 (stage C): every function body is a fresh epoch — plain
        // defns previously shared the caller's epoch, so a harvested fact from
        // one body (widen_bits' `%t8 = … i64`) answered for another body's
        // same-named register (main's `%t8 = bitcast … to ptr`) and a String
        // argument went out as `preserve(i32 %t8)` against a ptr parameter
        // (bit_string_roundtrip_wasm).
        self.fun.begin_epoch_public();
        let d: &crate::ast::Definition = spec.definition;
        // SPEC §2.4: a defn's own `approx` licenses its float arithmetic; the
        // precise default stands for every other body.
        self.fun
            .set_callable_float_licence(FloatLicence::from_names(
                d.modifiers.iter().map(|m| m.name.as_str()),
            ));
        let needs_state = spec.needs_state;
        // 2026-11-12 (H5 phase A): the caller supplies the callable's HIR
        // body (unique top-level defns only — duplicates get None and fall
        // back to AST). Replaces the backend-wide `hir_stmt_bodies` map.
        let hir_body = spec.hir_body;
        // 2026-11-12 (H5 phase C): the HIR body emits directly through the
        // statement seam — no AST substitution, no reconstruction. The pair
        // check validates slot alignment; on drift the plain AST body emits
        // as before (`BRIEV_HIR_EMIT=0` opts out entirely).
        // 2026-11-14 (A/B byte-identity): the pair walk runs in BOTH modes.
        // The statement walk emits compiler-inserted statements (owned-storage
        // releases, temp transfers); gating it on HIR mode made `BRIEV_HIR_EMIT=0`
        // skip every release and diverge (recommender: HIR freed a consumed
        // substring, AST leaked it). The mode now selects expression dispatch
        // only, which is what the A/B tripwire is meant to compare.
        let pair_hir: Option<&[crate::hir::stmt::HirStmt]> =
            super::emit_hir_stmt::hir_sourced_body(self, hir_body, &d.body);
        // A defn is not a state-machine transaction. Leaving the previous
        // txn's name here made emit_web_flush_batch treat every defn `term`
        // as a commit: a recursive title lookup flushed all 32 bound fields
        // per call (32k DOM effect passes in one browser rating click).
        self.fun.txn_name.clear();
        self.fun.destination_owner = Some(format!("defn:{}", d.name));
        self.fun.pending_cleanup.clear();
        self.fun.clear_locals();
        self.fun.enum_inline_slots.clear();
        self.fun.sret_call_slots.clear();
        self.fun.enum_out_slot = None;
        self.fun.object_out_slot = None;
        let sret_object = self.ctx.defn_object_sret.contains(&d.name);
        if sret_object {
            self.fun.object_out_slot = Some("%object_out".to_string());
            self.fun.object_out_type = d
                .output_type
                .as_ref()
                .and_then(|ot| ot.all_types().into_iter().next());
        } else {
            self.fun.object_out_type = None;
        }
        let sret_enum = self.ctx.defn_sret.contains(&d.name);
        if sret_enum {
            self.fun.enum_out_slot = Some("%enum_out".to_string());
            self.fun.enum_out_type = self
                .ctx
                .defn_return_types
                .get(&d.name)
                .and_then(|types| types.first().cloned());
        } else {
            self.fun.enum_out_type = None;
        }
        self.fun.volatile_raw_ptr_params = d
            .parameters
            .iter()
            .any(|(_, ty)| matches!(ty, crate::ast::Type::Ptr(_) | crate::ast::Type::PtrConst(_)));
        let needs_plain = self.plain_context_active() && self.ctx.defn_takes_plain(&d.name);
        self.fun.plain_ptr = needs_plain.then(|| "%plain".to_string());
        // 2026-10-16 (term-semantics plan §1): bare `term;` in this defn is
        // P-gated against the defn's postcondition.
        self.fun.item_post = Some(d.contract.post_condition.clone());
        // 2026-09-24: a stateless body must never reference %state — arena
        // lowering (emit_arena_alloc) consults this and falls back to malloc.
        self.fun.stateless_body = !needs_state;
        self.fun.reassigned_lets.clear();
        self.fun.expr_dedup_cache.clear();
        self.fun.is_static_bound = false;
        self.fun.ssa_old_int_regs.clear();
        self.fun.ssa_old_float_regs.clear();
        let ll_ret_ty = self.definition_ret_abi_ty(d);
        let has_ret = d.output_type.is_some() || !d.outputs.is_empty();
        let is_float_fn = ll_ret_ty == "float" || ll_ret_ty == "double";
        self.fun.fn_ret_ty = ll_ret_ty.clone();
        self.fun.returns_i64 = has_ret;
        self.fun.item_return_type = d
            .output_type
            .as_ref()
            .and_then(|ot| ot.all_types().into_iter().next())
            .or_else(|| d.outputs.first().cloned());
        let ll_name = self
            .definition_symbol_override
            .take()
            .unwrap_or_else(|| self.definition_symbol(&d.name).to_owned());
        if self.ctx.is_shared_lib {
            write!(out, "define dso_local {} @{}(", ll_ret_ty, ll_name).ok();
        } else {
            write!(out, "define {} @{}(", ll_ret_ty, ll_name).ok();
        }
        if needs_state {
            write!(out, "{}", self.ctx.state_ptr_param).ok();
        }
        if needs_plain {
            if needs_state {
                let _ = write!(out, ", ");
            }
            write!(out, "ptr noundef noalias nocapture align 8 %plain").ok();
        }
        if sret_enum {
            if needs_state || needs_plain {
                let _ = write!(out, ", ");
            }
            // 2026-11-03: this caller-owned result address is returned as an
            // integer handle. That return captures it: nocapture lets O3/LTO
            // discard stores later read through the returned address. Retain
            // this ABI until result calls stop returning the destination handle.
            write!(out, "ptr noalias align 8 %enum_out").ok();
        }
        if sret_object {
            if needs_state || needs_plain || sret_enum {
                let _ = write!(out, ", ");
            }
            write!(out, "ptr align 8 %object_out").ok();
        }
        // 2026-10-21 (TCO-safe sret): tail-recursive bodies receive their
        // sret call slots from the non-recursive caller. No per-frame alloca,
        // so LLVM can keep the self-call in tail position.
        let hoisted_sret = self
            .ctx
            .defn_hoisted_sret
            .get(&d.name)
            .cloned()
            .unwrap_or_default();
        for (i, callee) in hoisted_sret.iter().enumerate() {
            if needs_state || needs_plain || sret_enum || sret_object || i > 0 {
                let _ = write!(out, ", ");
            }
            let _ = callee;
            write!(out, "ptr align 8 %hsret{}", i).ok();
        }
        // 2026-10-21 (nested carrier slots): stable loop-carried storage for
        // inline nested state passed through recursive self-calls.
        let tail_carriers = self
            .ctx
            .generalized_destination_ownership
            .recursive_carrier_obligations(&d.name);
        for (i, carrier) in tail_carriers.iter().enumerate() {
            if needs_state
                || needs_plain
                || sret_enum
                || sret_object
                || !hoisted_sret.is_empty()
                || i > 0
            {
                let _ = write!(out, ", ");
            }
            write!(out, "ptr align 8 %carrier{}", i).ok();
        }
        for (i, (n, t)) in d.parameters.iter().enumerate() {
            if needs_state
                || needs_plain
                || sret_enum
                || sret_object
                || !hoisted_sret.is_empty()
                || !tail_carriers.is_empty()
                || i > 0
            {
                let _ = write!(out, ", ");
            }
            // 2026-07-04: dereferenceable(N) for Ptr<T> parameters.
            // LLVM parameter attributes on i64 scalars are rejected by
            // LLVM 18+ (only function-level attributes apply). Ptr<T>
            // parameters are also i64 (opaque pointer addresses) so
            // dereferenceable is ommitted — it only works on pointer
            // types, and Ptr<T> is an i64 at the LLVM level.
            let _ = write!(out, "{} %arg{}", self.llvm_type(t), i);
        }
        // 2026-07-04: Use #8 (argmemonly) for definitions.
        // Definitions never access @link trigger globals — they only
        // read/write through %state. argmemonly tells LLVM the function
        // only accesses memory through its pointer arguments.
        // 2026-09-06 (Phase 8): the section(".name") placement — a define
        // attribute (where the function's bytes live), consumed from the
        // parser's section modifier. The no-alloc obligation is proven at
        // the typecheck (check_section_proofs).
        let section_attr = defn_section_name(d)
            .map(|s| format!(" section \"{}\"", s))
            .unwrap_or_default();
        // 2026-09-09 (Family C, briev-native runtime): #8 (argmem) is a LIE
        // for defns that deref raw Int addresses — Load#/Store# over
        // inttoptr'd args are not "through pointer arguments", and LLVM's
        // optimizer exploits the lie under -O3 LTO (hoisted the foreach slot
        // load, miscompiled every string iteration). Defns with direct
        // raw-memory intrinsics emit with #13 (full memory(readwrite));
        // pure-Briev defns keep #8's alias-analysis benefits.
        // 2026-10-20 (BUGS.md "string concat miscompiles at -O2"): the check
        // is now TRANSITIVE (ctx.defn_touches_raw_memory). A caller with no
        // raw intrinsic of its own can still reach one through a callee —
        // `print_str` -> `write_all` -> `SysCall#`. Emitting #8 there told
        // LLVM the call touches no memory except through its pointer args,
        // and -O2 deleted every buffer-filling store before write(2): all
        // String concats printed empty. The caller's attribute must be at
        // least as permissive as its callees' effects.
        let base = d.name.split('$').next().unwrap_or(&d.name);
        let attr_idx = if self.ctx.defn_may_trap.contains(&d.name)
            || self.ctx.defn_may_trap.contains(base)
            || Self::definition_may_trap(&d.body)
        {
            // 2026-10-25: a call that may trap/halt is observable even when
            // its result is unused. #15 omits willreturn; #13 would still let
            // LLVM delete `unwrap(bad);` entirely.
            "#15"
        } else if self.ctx.defn_touches_raw_memory.contains(&d.name)
            || self.ctx.defn_touches_raw_memory.contains(base)
            || Self::definition_touches_raw_memory(&d.body)
        {
            "#13"
        } else {
            // PE-2: a settled effect summary with no writes, observable or
            // unknown sites, no escape and no non-argument reads licenses the
            // narrower read-only argmem contract. Every missing/defeated or
            // unsafe fact falls back to the pre-existing #8 behaviour.
            self.proven_readonly_defn_attr(d)
        };
        // 2026-09-23 (term_guard_value -O3 collapse): __exit calls
        // exit_group — it never returns. #13's willreturn lied to LLVM and
        // -O3 LTO collapsed the whole main (the EndProgram call site's
        // `unreachable` became UB). Emit it noreturn (#14).
        let attr_idx = if d.name == "exit_prog" {
            "#14"
        } else {
            attr_idx
        };
        writeln!(out, ") local_unnamed_addr {}{} {{", attr_idx, section_attr).ok();
        writeln!(out, "  entry:").ok();
        for (i, carrier) in tail_carriers.iter().enumerate() {
            self.fun
                .carrier_params
                .insert(carrier.param_index, format!("%carrier{}", i));
        }
        self.fun.ssa_old_int_regs.clear();
        self.fun.ssa_old_float_regs.clear();
        for (i, (n, t)) in d.parameters.iter().enumerate() {
            let raw = format!("%arg{}", i);
            // 2026-12-14 (#253): fixed arrays arrive as values. Use the
            // existing typed slot so indexing sees a local address and
            // forwarding still loads the by-value argument.
            if self.vector_array_llvm_type(t).is_some() || Self::parameter_is_reassigned(&d.body, n)
            {
                self.bind_mutable_parameter(out, n, t, &raw);
                continue;
            }
            let reg: String;
            // 2026-07-01: Use universe-declared box_op for parameter boxing.
            // If llvm_type is already i64, no boxing is needed (Int, UInt).
            // If a box_op exists, use the universe-driven emit_box_param to
            // widen from native type to i64. Otherwise, leave the parameter
            // in its native LLVM type (fixed-width integers like Int32, Native
            // storage types like Float64).
            //
            // This replaces the old pattern of matching on Type::char_()/Bool/etc.
            // The WHETHER-to-box decision is still type-category based (the
            // matches! check below), but the HOW-to-box decision now comes from
            // the universe's box_op field rather than hardcoded LLVM IR.
            let param_llvm_ty = self.llvm_type(t);
            // 2026-07-10: Phase 1 — struct params are passed by pointer (ptr).
            // Convert to i64 via ptrtoint so downstream field access code
            // (which does inttoptr + GEP) works unchanged. The round-trip
            // ptrtoint→inttoptr is eliminated by LLVM's optimizer.
            if param_llvm_ty == "ptr" {
                let conv = format!("%ac{}", i);
                writeln!(out, "  {} = ptrtoint ptr {} to i64", conv, raw).ok();
                // 2026-11-13 (aggregate-arg ABI): `%ac{i}` is a genuine i64 SSA
                // value. Record it, or a later outbound call marshalling sees
                // the register typed by its Briev type (a struct/aggregate
                // whose llvm_type is `ptr`) and forwards the i64 operand as a
                // `ptr` operand — invalid IR (`%ac0` defined i64, expected ptr;
                // BUGS.md). Downstream call sites read reg_llvm_ty to choose the
                // ptr/i64 conversion, so this must match the emitted value.
                self.fun
                    .record_value_width(conv.clone(), BOXED_WORD.to_string());
                // 2026-11-14 (#96): ABI pointer parameters use i64 handles
                // even on wasm32; cast-width adaptation needs the emitted type.
                self.fun
                    .value_llvm_ty
                    .insert(conv.clone(), "i64".to_string());
                // 2026-10-20 (pointer provenance): the raw ABI pointer is
                // already the canonical ptr for this argument; keep it instead
                // of re-inttoptr-ing the i64 at every access. It is defined in
                // the entry block, so it dominates all uses.
                self.fun
                    .canonical_ptrs
                    .insert(conv.clone(), raw.to_string());
                reg = conv;
            } else if param_llvm_ty == "i64" {
                reg = raw.clone();
                // 2026-10-21 (pointer provenance): a Ptr<T> parameter uses the
                // i64 address ABI. Seed ONE canonical ptr at entry so every
                // index/deref in this function shares provenance instead of
                // emitting a fresh inttoptr per access. This is the same
                // dominance-safe rule used for ptr-typed ABI parameters above.
                if matches!(t, crate::ast::Type::Ptr(_) | crate::ast::Type::PtrConst(_)) {
                    let p = self.fun.gen_reg();
                    self.emit_inttoptr(out, "  ", &p, &raw);
                    self.fun.canonical_ptrs.insert(raw.clone(), p);
                }
                // 2026-08-01 (B4): the SSO String-param {i64,i64} branch was
                // retired — a String param is a ptr (handled above) or an i64
                // address, never a fat pointer under the bits model.
            } else if self.is_boxed_type(t) {
                // 2026-07-12: box_op removed from ResolvedType — use hardcoded fallback.
                // 2026-07-31: Phase 3 (§8.4-D1) — boxed-type detection via
                // protocol membership (is_boxed_type), conversion via
                // emit_box_value_to_i64, replacing the name-match arm.
                let conv = format!("%ac{}", i);
                self.emit_box_value_to_i64(out, "  ", t, &raw, &conv, &format!("%ai{}", i));
                if self.is_protocol_member(t, "Float") {
                    self.fun
                        .reg_float_cache
                        .insert(conv.clone(), raw.to_string());
                } else {
                    // 2026-08-01 (audit): a boxed Bool/Char/Data param reg is
                    // already i64 in SSA; Print# needs to know it's boxed so it
                    // passes it directly (no zext) to __print_bool/__print_char.
                    self.fun.boxed_scalar_regs.insert(conv.clone());
                }
                reg = conv;
            } else {
                reg = raw;
            }
            self.fun.let_bindings.insert(n.clone(), reg.clone());
            // Boxed params (Bool/Char/String/Data) are stored as i64 in
            // let_bindings after boxing. Register as Type::int() so downstream
            // doesn't treat them as native i1/i32/i8*. Float stays Type::float()
            // (handled specially by ensure_float_reg via the cache).
            // 2026-07-01: This decision is type-category based (Bool/Char/
            // String/Data are semantically boxed types) and cannot be derived
            // from universe data alone — Int32 also has storage="Boxed" but
            // stays native in SSA.
            // 2026-07-01: Always store original type for ALL variable types,
            // not just boxed types. Custom types like RingBuffer<Int> need
            // their original type in let_original_types so that arrow strategy
            // dispatch (check_insert_strategy / check_extract_strategy) can
            // look up the type's InsertAt/ExtractFrom in the TypeUniverse.
            // Without this, <- and discard on RingBuffer would fall through
            // to the default List arena path, causing realloc on non-heap memory.
            self.fun.let_original_types.insert(n.clone(), t.clone());
            if self.is_boxed_int_type(t) {
                self.fun.let_binding_types.insert(n.clone(), Type::int());
            } else {
                self.fun.let_binding_types.insert(n.clone(), t.clone());
            }
        }
        // 2026-12-19 (#314): parameter prologue facts were recorded in the
        // current epoch and the parameter registers remain live in the body.
        // Carry those facts across the generated-name restart below so a
        // struct-parameter copy still knows `%ac0` is i64 on wasm32.
        let parameter_widths = self.fun.snapshot_current_widths();
        self.fun.restart_register_names();
        self.fun.restore_current_widths(parameter_widths);
        self.fun.terminated = false;
        // 2026-06-26: in_callable_txn must be true so Statement::Term in the
        // defn body emits a ret instruction (emit_stmt.rs line 78). Without
        // this, Statement::Term becomes a no-op, terminated stays false, and
        // the function falls through to "ret i64 0" — every defn silently
        // returns zero regardless of its actual computation.
        self.fun.in_callable_txn = true;
        // 2026-09-14 (machine-entry plan): an expression-bodied defn (no
        // `term`) returns its body's value on fallthrough — the tail reads
        // this register. Reset per-defn so stale values never leak.
        self.fun.last_expr_reg = None;
        self.fun.last_expr_ty = None;
        // 2026-08-04 (compiler-in-Briev): pre-declare entry-block allocas for
        // top-level lets that are reassigned inside a guard/loop — the
        // reassignment must NOT demote to an alloca at the assignment site
        // (dominance violation). The alloca is bound BEFORE the body so the
        // let's initial store and later stores both target the entry alloca.
        // 2026-10-16 (flaw 4 → S4): the sequence lives in the shared
        // emit_body_prologue (this defn driver resets `terminated` only).
        self.emit_body_prologue(
            out,
            &d.body,
            PrologueOpts {
                reset_terminated: true,
                ..Default::default()
            },
            (spec.hir_facts_aligned)
                .then_some(pair_hir)
                .flatten()
                .map(|hir| (hir, d.parameters.as_slice())),
        );
        // 2026-12-01 (#190): if the defn returns a struct, force all struct
        // literals in the body to be heap-allocated — the handles may escape
        // the function (e.g. through a match arm), and a stack frame image
        // dangles once the function returns. Always ASSIGN (never just set on
        // true) so a previous struct-returning defn cannot leak the flag into
        // this body.
        self.fun.match_arm_return_struct = d
            .output_type
            .as_ref()
            .and_then(|ot| ot.all_types().into_iter().next())
            .map(|ty| match ty {
                crate::ast::Type::Custom(name) => {
                    !self.is_enum_type_name(name.as_str())
                        && self.ctx.struct_types.contains_key(name.as_str())
                }
                _ => false,
            })
            .unwrap_or(false);
        if !hoisted_sret.is_empty() {
            for (i, callee) in hoisted_sret.iter().enumerate() {
                self.fun
                    .hoisted_sret_params
                    .insert(callee.clone(), format!("%hsret{}", i));
            }
            self.fun.tail_loop_fn = Some(d.name.clone());
        }

        // 2026-10-21 (P2-1 InlineLocal): one entry slot per local enum
        // constructor whose sole use is a local match/tag/payload consumer.
        for name in self.find_inline_enum_lets(d) {
            let slot = self.fun.next_reg_with_prefix("einl");
            writeln!(out, "  {} = alloca i64, i64 4", slot).ok();
            self.fun.enum_inline_slots.insert(name, slot);
        }
        // 2026-10-21 (P2-1 ReturnedSmall): caller slots for enum-returning
        // sret calls whose bound let is consumed only by local match/tag/
        // payload operations.
        for (name, callee) in self.find_sret_call_lets(d) {
            let slot = self.fun.next_reg_with_prefix("esrt");
            let words = self.enum_image_words_for_defn(&callee);
            writeln!(out, "  {} = alloca i64, i64 {}", slot, words).ok();
            self.fun.sret_call_slots.insert(name, slot);
        }
        // 2026-10-20 (pointer provenance): seed the per-function Ptr-field
        // cache from the entry block. Entry definitions dominate every use;
        // a store to the field invalidates its entry for the rest of the
        // function (subsequent loads reload at their own site).
        if needs_state {
            self.preload_state_ptr_fields(out);
        }
        // 2026-10-23 (tail-loop lowering): lower an eligible direct
        // self-tail-recursive defn to an explicit loop. The recursive call
        // becomes a store-to-parameter-slot backedge; the body is emitted
        // once after the header. Entry allocas stay above the branch, so no
        // stack growth remains to disable tail-call elimination.
        let tail_loop_enabled = self.tail_loop_enabled(d);
        if tail_loop_enabled {
            let header = format!(".tail_header_{}", self.fun.txn_counter);
            // A loop-carried nested enum cannot point into a reusable sret
            // temporary. Seed the proven carrier image from the incoming
            // state, then make the parameter binding refer to that carrier.
            for carrier in &tail_carriers {
                let Some((name, ty)) = d.parameters.get(carrier.param_index) else {
                    continue;
                };
                let Some(initial) = self.fun.let_bindings.get(name).cloned() else {
                    continue;
                };
                let Some(hidden) = self.fun.carrier_params.get(&carrier.param_index).cloned()
                else {
                    continue;
                };
                let words = self.enum_image_words(Some(ty));
                let src = self.fun.gen_reg();
                writeln!(out, "  {} = inttoptr i64 {} to ptr", src, initial).ok();
                self.emit_word_image_copy(
                    out,
                    "  ",
                    WordImageCopy {
                        source: &src,
                        destination: &hidden,
                        words,
                    },
                );
                let handle = self.fun.gen_reg();
                writeln!(out, "  {} = ptrtoint ptr {} to i64", handle, hidden).ok();
                self.fun.let_bindings.insert(name.clone(), handle);
            }
            let mut param_slots = Vec::with_capacity(d.parameters.len());
            for (name, ty) in &d.parameters {
                let slot = self.fun.next_reg_with_prefix("tpsl");
                writeln!(out, "  {} = alloca i64, align 8", slot).ok();
                let binding = self
                    .fun
                    .let_bindings
                    .get(name)
                    .cloned()
                    .unwrap_or_else(|| "0".to_string());
                // Mutable params bind to an alloca; load the native value first.
                let value = if self.fun.native_parameter_slots.contains(&binding) {
                    let loaded = self.fun.gen_reg();
                    writeln!(
                        out,
                        "  {} = load {}, ptr {}",
                        loaded,
                        self.llvm_type(ty),
                        binding
                    )
                    .ok();
                    self.adapt_to_i64(
                        out,
                        "  ",
                        &crate::backend::llvm::TypedRegister {
                            name: loaded,
                            ty: ty.clone(),
                        },
                    )
                } else if self.tail_loop_binding_is_i64(ty) {
                    binding
                } else {
                    self.adapt_to_i64(
                        out,
                        "  ",
                        &crate::backend::llvm::TypedRegister {
                            name: binding,
                            ty: ty.clone(),
                        },
                    )
                };
                writeln!(out, "  store i64 {}, ptr {}", value, slot).ok();
                param_slots.push((name.clone(), slot));
            }
            self.fun.tail_param_slots = param_slots;
            // 2026-11-16 (M2 tail-loop owned destruction): the owned slots the
            // loop must free at every backedge. A `first` bit is allocated only
            // for slots whose first backedge must be skipped (the caller passed
            // static storage, which nothing owns and nothing may free).
            let mut owned_slots = Vec::new();
            if let Some(plan) = self.ctx.owned_tail_params.get(&d.name).cloned() {
                for p in &plan {
                    let Some((name, slot)) = self.fun.tail_param_slots.get(p.index).cloned() else {
                        continue;
                    };
                    let flag = if p.free_first {
                        None
                    } else {
                        let flag = self.fun.next_reg_with_prefix("tofs");
                        writeln!(out, "  {} = alloca i1, align 1", flag).ok();
                        writeln!(out, "  store i1 true, ptr {}", flag).ok();
                        Some(flag)
                    };
                    owned_slots.push(crate::backend::llvm::context::TailOwnedSlot {
                        index: p.index,
                        param: name,
                        slot,
                        flag,
                        storage: p.storage,
                        exit_transfers: p.exit_transfers,
                    });
                }
            }
            self.fun.tail_owned_slots = owned_slots;
            // A tail loop has no loop-engine preheader to flush deferred
            // constant-field allocations into. Emit any queued allocation now
            // (it dominates the header) and keep body allocations inline.
            self.flush_pending_struct_allocas(out);
            self.fun.defer_struct_allocas = false;
            writeln!(out, "  br label %{}", header).ok();
            writeln!(out, "{}:", header).ok();
            self.fun.cur_block = Some(header.clone());
            self.fun.tail_loop_header = Some(header.clone());
            self.fun.tail_loop_fn = Some(d.name.clone());
            self.fun.tail_loop_backedge = false;
            for ((name, ty), (_, slot)) in
                d.parameters.iter().zip(self.fun.tail_param_slots.clone())
            {
                let loaded = self.fun.gen_reg();
                writeln!(out, "  {} = load i64, ptr {}", loaded, slot).ok();
                let mutable_binding = self
                    .fun
                    .let_bindings
                    .get(name)
                    .cloned()
                    .filter(|b| self.fun.native_parameter_slots.contains(b));
                let value = if mutable_binding.is_some() || !self.tail_loop_binding_is_i64(ty) {
                    self.adapt_from_i64(out, "  ", &loaded, ty)
                } else {
                    loaded
                };
                // Mutable params keep their alloca binding; store the native
                // value back so body reads see the loop-carried state.
                if let Some(binding) = mutable_binding {
                    writeln!(
                        out,
                        "  store {} {}, ptr {}",
                        self.llvm_type(ty),
                        value,
                        binding
                    )
                    .ok();
                    continue;
                }
                self.fun.let_bindings.insert(name.clone(), value);
            }
        }
        let body_len = d.body.len();
        // 2026-11-12 (H5 phase C): the body loop walks the pair — pure
        // inserts flush natively before each source slot; the paired HIR
        // statement emits natively with the SOURCE statement as splice
        // (counted native/fallback). Without a valid pair this is the plain
        // AST walk; the HIR statement at the same index still attempts
        // native emission first, exactly as before the pair seam existed.
        let mut hi = 0usize;
        let mut ai = 0usize;
        while ai < body_len {
            if self.fun.terminated {
                break;
            }
            if let Some(pair) = pair_hir {
                if let Some(reg) =
                    super::emit_hir_stmt::emit_pending_inserts(self, out, pair, &mut hi, "  ")
                {
                    self.fun.last_expr_reg = Some(reg.name);
                    self.fun.last_expr_ty = Some(reg.ty.clone());
                    continue;
                }
            }
            let s = &d.body[ai];
            ai += 1;
            let hir_stmt = pair_hir.and_then(|p| p.get(hi));
            // 2026-10-05 (json.bv tail-match): a value-returning defn whose
            // body ENDS in a bare `match` must emit the EXPRESSION match —
            // the phi merges arm values and last_expr_reg points at the
            // merge. The void statement-match path (.smt_*) is for matches
            // used as statements; routed here it left last_expr_reg citing
            // an arm-local register, producing non-dominating `ret` IR that
            // clang rejected (silent miscompile). Void defns keep the
            // statement path (their arms may be void txn calls). The check
            // fires on the true last slot: no trailing insert may follow.
            let last_slot = ai == body_len
                && pair_hir.is_none_or(|p| {
                    p[hi + 1..]
                        .iter()
                        .all(|h| super::emit_hir_stmt::is_pure_insert(&h.kind))
                });
            if last_slot && ll_ret_ty != "void" {
                if let crate::ast::Statement::Expression(e @ crate::ast::Expr::Match(..)) = s {
                    let reg = self.emit_expr(out, e, "  ");
                    self.fun.last_expr_reg = Some(reg.name);
                    self.fun.last_expr_ty = Some(reg.ty.clone());
                    hi += usize::from(hir_stmt.is_some());
                    continue;
                }
            }
            if let Some(reg) =
                super::emit_hir_stmt::emit_body_statement(self, out, hir_stmt, s, "  ")
            {
                self.fun.last_expr_reg = Some(reg.name);
                self.fun.last_expr_ty = Some(reg.ty.clone());
            }
            hi += usize::from(hir_stmt.is_some());
        }
        // Trailing pure inserts after the last source slot (skip when the
        // body terminated — same statements the substituted walk skipped).
        if let Some(pair) = pair_hir {
            while !self.fun.terminated {
                match super::emit_hir_stmt::emit_pending_inserts(self, out, pair, &mut hi, "  ") {
                    Some(reg) => {
                        self.fun.last_expr_reg = Some(reg.name);
                        self.fun.last_expr_ty = Some(reg.ty.clone());
                    }
                    None => break,
                }
            }
        }
        // 2026-08-09 (Phase 10): a fallthrough exit runs registered defers.
        self.flush_defer_cleanup(out, "  ");
        // Foreign destructor cleanup: emit OnExit calls before returning
        self.emit_on_exit_cleanup(out, "  ");
        if !self.fun.terminated {
            if is_float_fn {
                writeln!(out, "  ret float 0.0").ok();
            } else if d.outputs.is_empty() && d.output_type.is_none() {
                // 2026-07-23: Check both legacy outputs and modern output_type.
                // Without this, definitions using -> Int (which sets output_type
                // but leaves outputs empty) get ret void while the function
                // signature says i64.
                writeln!(out, "  ret void").ok();
            } else {
                // 2026-07-23: Emit the correct zero value for the return type.
                // Previously always used "ret i64 0", which broke functions
                // returning ptr, float, double, etc.
                // 2026-09-06: `-> Void` (output_type Some(Single(Void))) has a
                // declared but empty return — ret void, no value (was
                // `ret void 0`, rejected by clang).
                if ll_ret_ty == "void" {
                    writeln!(out, "  ret void").ok();
                } else if let Some(reg) = self
                    .fun
                    .last_expr_reg
                    .clone()
                    .filter(|r| reg_defined_in_fn(out, r))
                {
                    // 2026-09-14 (machine-entry plan): an expression-bodied
                    // defn returns its body's value. 2026-11-10 (kiosk S1):
                    // generalized beyond i64 — the previous ptr branch
                    // returned null, so an expression-bodied `-> String` defn
                    // dropped its match result (`ret ptr null`).
                    let val_ty = self
                        .fun
                        .last_expr_ty
                        .as_ref()
                        .map(|t| self.llvm_type(t))
                        .unwrap_or_else(|| ll_ret_ty.clone());
                    let converted = if val_ty == ll_ret_ty {
                        reg.clone()
                    } else if val_ty == "i64" && ll_ret_ty == "ptr" {
                        let c = self.fun.gen_reg();
                        writeln!(out, "  {} = inttoptr i64 {} to ptr", c, reg).ok();
                        c
                    } else if val_ty == "ptr" && ll_ret_ty == "i64" {
                        let c = self.fun.gen_reg();
                        writeln!(out, "  {} = ptrtoint ptr {} to i64", c, reg).ok();
                        c
                    } else {
                        reg.clone()
                    };
                    writeln!(out, "  ret {} {}", ll_ret_ty, converted).ok();
                } else {
                    // 2026-11-11 (verify-bodies): the fallback used to trust
                    // `last_expr_reg` unconditionally. A body whose every path
                    // terminates inside `when` guards leaves that register
                    // ALLOCATED BUT NEVER DEFINED (the value lived inside the
                    // guard), so `ret i64 %t17` referenced an undefined value
                    // and `opt` rejected the module. An undefined result
                    // register is treated as "no expression value", which
                    // falls back to the typed zero below — always valid IR.
                    let zero_val = match ll_ret_ty.as_str() {
                        "ptr" => "null",
                        "float" | "double" => "0.0",
                        _ => "0",
                    };
                    writeln!(out, "  ret {} {}", ll_ret_ty, zero_val).ok();
                }
            }
        }
        writeln!(out, "}}").ok();
        // Body closed — restore stateful default for whatever emits next
        // (txns, reactor_tick, main, probes all take %state).
        self.fun.stateless_body = false;
        // Phase 4.5: Emit dso_local export wrapper if #export modifier present
        self.emit_export_boundary_wrapper(
            out,
            ExportWrapperSpec {
                definition: d,
                ll_name: &ll_name,
                ll_ret_ty: &ll_ret_ty,
                needs_state,
            },
        );
    }

    /// 2026-10-13 (static trait-constrained generics, SPEC §8.6, S6): emit a
    /// monomorphized copy of a generic defn under `mangled`, with `subst`
    /// (type param → concrete type) applied to its parameter types and return
    /// type. The body is unchanged — it references parameters by name, and
    /// because each parameter now carries its concrete type, a trait-method
    /// call inside the body resolves against the concrete type (the free-call
    /// UFCS in emit_user_call). `type_params` is cleared so the copy is treated
    /// as an ordinary (concrete) defn by emit_definition.
    pub(crate) fn emit_specialized_definition(
        &mut self,
        out: &mut String,
        mangled: &str,
        base: &str,
        subst: &std::collections::HashMap<String, crate::ast::Type>,
    ) {
        let Some(base_defn) = self.ctx.generic_defns.get(base).cloned() else {
            return;
        };
        let mut specialized = base_defn;
        specialized.name = mangled.to_string();
        specialized.type_params = Vec::new();
        for (_, ty) in specialized.parameters.iter_mut() {
            *ty = crate::typechecker::substitute_type(ty, subst);
        }
        specialized.output_type = specialized
            .output_type
            .map(|ot| substitute_output_type(&ot, subst));
        // 2026-10-14 (PR-15 follow-up fix): substitute the BODY's inline type
        // annotations too — the S6 pass substituted params/return only, so a
        // body cast like `0 as T` (result.bv unwrap) kept the generic target,
        // the match arms were judged heterogeneous, and every arm value was
        // union-boxed: `unwrap: Result<Int, Int> -> Int` returned a box
        // handle and fs_smoke trunc printed a heap pointer. To undo: remove
        // this walk + typechecker::substitute_stmt_types.
        for stmt in specialized.body.iter_mut() {
            crate::typechecker::substitute_stmt_types(stmt, subst);
        }
        // 2026-11-05 (H3.6): under the flag the specialization is derived by
        // HIR substitution (hir::specialize) and its body feeds the statement
        // seam; the AST-substituted body above stays as the fallback/splice
        // source, and debug builds pin HIR substitution == AST substitution
        // statement-for-statement (the golden: iter_chain_multi's trait
        // generics). A base without HIR (duplicates, non-top-level) keeps the
        // pure-AST path. 2026-11-12 (H5 phase A): the derived body is passed
        // straight to emit_definition — no map insert/refill round-trip.
        let mut spec_hir_body: Option<Vec<crate::hir::stmt::HirStmt>> = None;
        if crate::backend::hir_emit_enabled() {
            if let Some(base_hir) = self.ctx.generic_hir.get(base).cloned() {
                let mut ids = crate::hir::ids::IdSupply::default();
                if let Some(spec_hir) = crate::hir::specialize::specialize_with_substitution(
                    &base_hir,
                    subst,
                    mangled,
                    &std::collections::HashMap::new(),
                    &mut ids,
                ) {
                    // 2026-11-09 (verification program P1): re-verify the
                    // substituted tree at the point of origin.
                    #[cfg(debug_assertions)]
                    if let Err(err) = crate::hir::verify_single_callable(&spec_hir) {
                        panic!("specialized HIR verification failed for {mangled}: {err}");
                    }
                    spec_hir_body = Some(spec_hir.body.statements);
                }
            }
        }
        let needs_state = self
            .ctx
            .defn_needs_state
            .get(mangled)
            .copied()
            .unwrap_or(true);
        self.emit_definition(
            out,
            DefinitionEmitSpec {
                definition: &specialized,
                needs_state,
                hir_body: spec_hir_body.as_deref(),
                hir_facts_aligned: false,
            },
        );
    }

    // 2026-06-13: Added ptr %state param — definitions can access global state.

    /// Emit one canonical `ptr` per Ptr state field at function entry.
    /// `load_field_type` reuses the cache until `store_field_type` invalidates
    /// that field; after invalidation the next load is emitted fresh and is not
    /// cached again (so no cache value can be reused from a non-dominating
    /// block). Zero runtime cost beyond one pointer load per field per call,
    /// which LLVM dead-code-eliminates when unused.
    fn preload_state_ptr_fields(&mut self, out: &mut String) {
        let mut idxs: Vec<usize> = self
            .ctx
            .field_briev_types
            .iter()
            .enumerate()
            .filter(|(_, t)| matches!(t, Type::Ptr(_) | Type::PtrConst(_)))
            .map(|(i, _)| i)
            .collect();
        idxs.sort_unstable();
        for idx in idxs {
            if let Some((val, _)) = self.load_field_type(out, "  ", idx) {
                let ptr = self.canonical_ptr(out, "  ", &val);
                self.fun
                    .state_ptr_cache
                    .insert(idx, (val.clone(), ptr.clone()));
                self.fun.canonical_ptrs.insert(val, ptr);
            }
        }
    }

    /// PE-2 consumer: choose #16 only when the settled HIR effect summary
    /// proves the definition is read-only, cannot escape, has no observable
    /// or unknown sites, and reads no memory outside its parameter arguments.
    /// The `DefId` is resolved once from the unique top-level spelling; the
    /// fact lookup and census token use that stable identity, never the name.
    fn proven_readonly_defn_attr(&mut self, d: &crate::ast::Definition) -> &'static str {
        use crate::hir::{ConsumerId, FactStatus};
        const CONSUMER: &str = "llvm.defn.memory_attr";
        const OBLIGATION: &str = "llvm.memory_attr.argmem_read";
        const ORIGIN: &str = "llvm.defn";
        // Generic specializations carry a mangled symbol (`base$Type`). The
        // fact layer is built from un-specialized HIR, so a base summary is
        // not type-parameter-sensitive; use the conservative baseline until
        // specialized HIR facts are available.
        let Some(def_id) = self.hir_top_level_defn_ids.get(&d.name).copied() else {
            return "#8";
        };
        let key = def_id.0.to_string();
        let record = match self.hir_fact_layer.effects_for_callable(def_id) {
            FactStatus::Proven(record) => record.clone(),
            FactStatus::Defeated(terms) => {
                let reason = terms
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(",");
                crate::proof_census::record_missing_fact(
                    crate::proof_census::SiteKind::Other,
                    OBLIGATION,
                    ORIGIN,
                    &key,
                    &reason,
                );
                return "#8";
            }
            FactStatus::Unknown => {
                crate::proof_census::record_missing_fact(
                    crate::proof_census::SiteKind::Other,
                    OBLIGATION,
                    ORIGIN,
                    &key,
                    "unknown effect summary",
                );
                return "#8";
            }
        };
        let Some(summary) = record.value() else {
            crate::proof_census::record_missing_fact(
                crate::proof_census::SiteKind::Other,
                OBLIGATION,
                ORIGIN,
                &key,
                "effect summary unavailable",
            );
            return "#8";
        };
        if let Some(reason) = readonly_attr_rejection(summary, def_id) {
            crate::proof_census::record_missing_fact(
                crate::proof_census::SiteKind::Other,
                OBLIGATION,
                ORIGIN,
                &key,
                &reason,
            );
            return "#8";
        }
        let consumer = ConsumerId::new(CONSUMER);
        let consumed = crate::proof_census::consume_hir_fact_from_layer(
            &self.hir_fact_layer,
            &mut self.hir_consumer_registry,
            &consumer,
            &record.id,
            crate::proof_census::SiteKind::Other,
            OBLIGATION,
            ORIGIN,
            &key,
        );
        if consumed {
            self.used_argmem_read_attr = true;
            "#16"
        } else {
            "#8"
        }
    }

    /// 2026-09-09 (Family C, briev-native runtime): does this defn body DIRECTLY
    /// call a raw-memory intrinsic? Load#/Store#/Alloc#/Free#/Copy#/Fill#/
    /// VolatileLoad#/VolatileStore#/SysCall# deref (or expose) inttoptr'd Int
    /// addresses — such defns must emit with #13 (full memory(readwrite)) since
    /// memory(argmem)'s "through pointer arguments" contract does not hold for
    /// int-address accesses. Helpers called with their own attrs are NOT scanned
    /// (the callee's attribute governs its own accesses).
    /// 2026-10-25: a defn may trap/halt directly or through nested statements.
    /// Calls to it are observable even when the result is unused.
    pub(crate) fn definition_may_trap(stmts: &[Statement]) -> bool {
        fn expr_may_trap(expr: &Expr) -> bool {
            match expr {
                Expr::Call(name, args, _) => {
                    crate::intrinsic_signatures::raw_access_width_arg(name)
                        .and_then(|index| args.get(index))
                        .is_some_and(|width| !matches!(width, Expr::Decimal(_)))
                }
                Expr::Block(body) => body.iter().any(stmt_may_trap),
                Expr::If(_, then_expr, else_expr) => {
                    expr_may_trap(then_expr) || else_expr.as_deref().map_or(false, expr_may_trap)
                }
                Expr::Match(_, arms) => arms.iter().any(|arm| expr_may_trap(&arm.body)),
                _ => false,
            }
        }
        fn stmt_may_trap(stmt: &Statement) -> bool {
            // 2026-11-30: a process exit in a Briev defn also violates
            // willreturn. LTO could erase the synthesized entry invoking it.
            if matches!(
                stmt,
                Statement::Trap | Statement::Halt | Statement::EndProgram(_)
            ) {
                return true;
            }
            let mut nested = false;
            crate::ast::visit::walk_stmts(std::slice::from_ref(stmt), &mut |expr| {
                if expr_may_trap(expr) {
                    nested = true;
                }
            });
            if nested {
                return true;
            }
            match stmt {
                Statement::Guarded(_, body)
                | Statement::Block(body)
                | Statement::SyncBlock(body)
                | Statement::Defer(body)
                | Statement::Mutex(body) => body.iter().any(stmt_may_trap),
                Statement::Foreach { body, .. } => body.iter().any(stmt_may_trap),
                Statement::Match { arms, .. } => {
                    arms.iter().any(|arm| arm.body.iter().any(stmt_may_trap))
                }
                Statement::InlineDefn(d) => d.body.iter().any(stmt_may_trap),
                _ => false,
            }
        }
        stmts.iter().any(stmt_may_trap)
    }

    pub(crate) fn definition_touches_raw_memory(stmts: &[Statement]) -> bool {
        // 2026-10-20 (pointer provenance): a raw `Ptr<T>` index/deref is memory
        // access even when no `Load#`/`Store#` intrinsic spelling appears. The
        // access lowers through `inttoptr`, so `memory(argmem)` is a lie: LLVM may
        // hoist/CSE a sibling load across a store (the recommender `picked[]`
        // stale read). Treat every index/deref as raw memory conservatively; the
        // exhaustive visitor keeps this from drifting as Expr grows. Malloc# is
        // the allocating sibling (two identical calls must stay distinct).
        // Undo: replace this visitor with a type-aware Ptr-base check, never
        // remove the raw-memory classification.
        const RAW: &[&str] = &[
            "Malloc#",
            "Load#",
            "Store#",
            "Alloc#",
            "Free#",
            "Copy#",
            "Fill#",
            "VolatileLoad#",
            "VolatileStore#",
            "SysCall#",
        ];
        let mut found = false;
        crate::ast::visit::walk_stmts(stmts, &mut |e| {
            if found {
                return;
            }
            match e {
                Expr::Call(name, _, _) if RAW.iter().any(|r| *r == name.as_str()) => {
                    found = true;
                }
                Expr::Index(_, _) | Expr::Deref(_) => found = true,
                _ => {}
            }
        });
        found
    }
    // Was missing the state pointer, causing invalid LLVM IR (SSA value out of scope).

    // 2026-07-04: Return the known !range bounds for a Briev type based on
    // its byte size in the type universe.  Narrow integer types have
    // representation-level ranges that LLVM can exploit for bounds-check
    // elimination — no contract precondition required.
    // Two-tier range system:
    // 1. Type-driven: from universe byte size (always available, no contract)
    // 2. Contract-driven: from [pre] constraints (may tighten type-driven range)
    // Returns None for types without a known range (Int is unbounded, Float
    // is not range-constrained).
    fn type_driven_range(universe: &TypeUniverse, ty: &Type) -> Option<(i64, i64)> {
        // 2026-07-14: byte_size removed from TypeUniverse, use ResolvedType.bytes instead.
        let key = ty.universe_key()?;
        let resolved = universe.get(key)?;
        // 2026-07-31: Phase 3 (§8.3) — byte→range is a representation fact
        // (N bytes = unsigned range [0, 2^(8N))), DERIVED from resolved.bytes
        // instead of a hardcoded 1/2-byte table. Behavior unchanged for the
        // 1/2-byte cases the previous table covered.
        match resolved.bytes {
            1 | 2 => Some((0, 1i64 << (resolved.bytes * 8))),
            _ => None,
        }
    }

    /// Emit a range metadata node in the LLVM integer width of the field's
    /// storage type. LLVM range metadata requires its bounds to be the same
    /// integer type as the load they annotate — `!range !{ i64 0, i64 256 }`
    /// on a `load i8` (Bool/UInt8/Int8 fields) is malformed and crashes clang
    /// (computeKnownBitsFromRangeMetadata, APInt::setBitsSlowCase). Returns
    /// the metadata id, or None if the bound does not fit the field width
    /// (the range is vacuous for that type and must be skipped).
    /// 2026-08-01: exposed by the entry!/args! plugin's Bool done-flags.
    fn emit_range_metadata(
        range_meta: &mut Vec<String>,
        field_llvm_ty: &str,
        lo: i64,
        hi: i64,
        metadata_counter: &mut usize,
    ) -> Option<usize> {
        // Extract the integer width from the LLVM type ("i8"/"i16"/"i32"/"i64").
        // 2026-09-02 (plan fundamental-parent-membership): range metadata is
        // INTEGER-only in LLVM — a float storage type ("half"/"float"/
        // "double") must skip it entirely; the old `or(Some(64))` default
        // laundered non-integer types into malformed `!{ half ... }` nodes
        // once Float16 state slots resolved natively. Undo: restore the
        // or(Some(64)) fallback.
        let Some(bits): Option<u32> = field_llvm_ty.strip_prefix('i').and_then(|s| s.parse().ok())
        else {
            return None;
        };
        // The range bounds must be representable in `bits`. For a signed load
        // width N, LLVM interprets range bounds as that integer type; hi must
        // fit. If the bound exceeds the width (e.g. 256 in i8), the range is
        // vacuous for this storage type — skip it. 64-bit uses the full i64
        // span (1 << 63 overflows a signed i64, so handle it explicitly).
        let (max_signed, min_signed) = if bits >= 64 {
            (i64::MAX, i64::MIN)
        } else {
            (1i64 << (bits - 1), -(1i64 << (bits - 1)))
        };
        if lo >= hi || hi > max_signed || lo < min_signed {
            return None;
        }
        let mi = super::reserve_metadata_ids(metadata_counter, 1);
        range_meta.push(format!(
            "!{} = !{{ {} {}, {} {} }}",
            mi, field_llvm_ty, lo, field_llvm_ty, hi
        ));
        Some(mi)
    }

    /// 2026-07-27: Rewrite identifier references in a statement to use cold-function
    /// parameter names. Each Expr::Identifier matching a field_name is replaced with
    /// the corresponding parameter name (__cp_{field}).
    fn rewrite_stmt_idents(
        stmt: &Statement,
        field_names: &[String],
        param_names: &[String],
    ) -> Statement {
        use crate::ast::*;
        match stmt {
            Statement::Let {
                name,
                names,
                ty,
                expr,
                modifiers,
            } => Statement::Let {
                name: name.clone(),
                names: names.clone(),
                ty: ty.clone(),
                expr: expr
                    .as_ref()
                    .map(|e| Self::rewrite_expr_idents(e, field_names, param_names)),
                modifiers: modifiers.clone(),
            },
            Statement::Expression(e) => {
                Statement::Expression(Self::rewrite_expr_idents(e, field_names, param_names))
            }
            Statement::Assign(lhs, rhs) => Statement::Assign(
                Self::rewrite_expr_idents(lhs, field_names, param_names),
                Self::rewrite_expr_idents(rhs, field_names, param_names),
            ),
            Statement::Term(Some(e)) => {
                Statement::Term(Some(Self::rewrite_expr_idents(e, field_names, param_names)))
            }
            Statement::Tail(e) => {
                Statement::Tail(Self::rewrite_expr_idents(e, field_names, param_names))
            }
            Statement::EndProgram(Some(e)) => {
                Statement::EndProgram(Some(Self::rewrite_expr_idents(e, field_names, param_names)))
            }
            Statement::Guarded(cond, body) => Statement::Guarded(
                Self::rewrite_expr_idents(cond, field_names, param_names),
                body.iter()
                    .map(|s| Self::rewrite_stmt_idents(s, field_names, param_names))
                    .collect(),
            ),
            _ => stmt.clone(),
        }
    }

    fn rewrite_expr_idents(expr: &Expr, field_names: &[String], param_names: &[String]) -> Expr {
        use crate::ast::*;
        match expr {
            Expr::Identifier(name) => {
                if let Some(pos) = field_names.iter().position(|f| f == name) {
                    Expr::Identifier(param_names[pos].clone())
                } else {
                    Expr::Identifier(name.clone())
                }
            }
            Expr::Call(name, args, id) => Expr::Call(
                name.clone(),
                args.iter()
                    .map(|a| Self::rewrite_expr_idents(a, field_names, param_names))
                    .collect(),
                *id,
            ),
            Expr::BinaryOp(op, lhs, rhs) => Expr::BinaryOp(
                *op,
                Box::new(Self::rewrite_expr_idents(lhs, field_names, param_names)),
                Box::new(Self::rewrite_expr_idents(rhs, field_names, param_names)),
            ),
            Expr::UnaryOp(op, e) => Expr::UnaryOp(
                *op,
                Box::new(Self::rewrite_expr_idents(e, field_names, param_names)),
            ),
            Expr::Cast(inner, target) => Expr::Cast(
                Box::new(Self::rewrite_expr_idents(inner, field_names, param_names)),
                target.clone(),
            ),
            Expr::Field(obj, f) => Expr::Field(
                Box::new(Self::rewrite_expr_idents(obj, field_names, param_names)),
                f.clone(),
            ),
            Expr::Index(obj, idx) => Expr::Index(
                Box::new(Self::rewrite_expr_idents(obj, field_names, param_names)),
                Box::new(Self::rewrite_expr_idents(idx, field_names, param_names)),
            ),
            Expr::Block(stmts) => Expr::Block(
                stmts
                    .iter()
                    .map(|s| Self::rewrite_stmt_idents(s, field_names, param_names))
                    .collect(),
            ),
            Expr::List(elems) | Expr::Tuple(elems) => {
                let n: Vec<Expr> = elems
                    .iter()
                    .map(|e| Self::rewrite_expr_idents(e, field_names, param_names))
                    .collect();
                if let Expr::List(_) = expr {
                    Expr::List(n)
                } else {
                    Expr::Tuple(n)
                }
            }
            Expr::Deref(inner) => Expr::Deref(Box::new(Self::rewrite_expr_idents(
                inner,
                field_names,
                param_names,
            ))),
            Expr::AddrOf(inner) => Expr::AddrOf(Box::new(Self::rewrite_expr_idents(
                inner,
                field_names,
                param_names,
            ))),
            _ => expr.clone(),
        }
    }

    /// 2026-11-18 (issue #7, Phase 1): post-outline validation. Every
    /// identifier left in a rewritten cold-guard body (i.e. NOT replaced by a
    /// `__cp_<name>` param) must be a symbol this module actually emits a
    /// global for — a compile-time constant, an `init` global, a plain global,
    /// an MMIO pin, or a synthetic/runtime symbol. An identifier that is NOT
    /// one of those is the silent-zero shape: `collect_idents` captured it as a
    /// `__cp_` param but `rewrite_stmt_idents` did NOT substitute it (a
    /// rewrite-completeness gap), so the cold body references the ORIGINAL name,
    /// which is not a param of the cold function. `emit_identifier_load`
    /// (class D, `emit_expr.rs:2030`) would then warn and materialise 0 — a
    /// correctness bug that is invisible in the IR until runtime.
    ///
    /// The validation is a HARD ERROR (not a warning): a silent 0 in an
    /// outlined guard changes program behaviour, and the class-D warning would
    /// be buried in the output. The fix for a firing diagnostic is to repair
    /// `collect_idents`/`rewrite_stmt_idents` coverage — not to let the value
    /// vanish.
    ///
    /// Undo: delete this call from the cold-function emission loop and the
    /// helper; class D remains as the safety net (warn + zero).
    fn validate_cold_body_idents(
        &mut self,
        body: &[Statement],
        field_names: &[String],
        param_names: &[String],
        cold_name: &str,
    ) {
        // Rewrite the body the same way emission does, then collect every
        // identifier that survived (i.e. was not a `__cp_` param).
        let mut survivors: Vec<String> = Vec::new();
        for stmt in body {
            let rewritten = Self::rewrite_stmt_idents(stmt, field_names, param_names);
            Self::collect_remaining_idents(&rewritten, &mut survivors);
        }
        survivors.sort();
        survivors.dedup();
        // A `__cp_` param is a param of the cold function — it is always
        // resolvable (registered in `let_bindings` during emission). Exclude
        // them from the survivor check. The remaining identifiers must be
        // module globals: use the SAME predicate as `emit_identifier_load`
        // class-D (`ident_is_module_global`) so the validation and emission
        // never disagree.
        let mut bad: Vec<String> = survivors
            .into_iter()
            .filter(|name| !name.starts_with("__cp_") && !self.ident_is_module_global(name))
            .collect();
        if bad.is_empty() {
            return;
        }
        // Turn the silent-zero into a loud diagnostic. A hard `panic!` would
        // abort the whole compile mid-emission; a `warnings` entry is the
        // project's convention for codegen diagnostics (class D, emit_expr.rs
        // uses the same channel), and the message is unambiguously an error —
        // the value WILL silently become 0 and the program will be wrong.
        self.warnings.push(format!(
            "error: cold function `@{cold_name}` references `{name}` which has no storage in this module — it is not a param, a constant, an init, a plain global, or an MMIO pin. This is an outlining rewrite gap (the identifier was captured by `collect_idents` but not substituted by `rewrite_stmt_idents`); the value would silently become 0. Fix the rewrite coverage.\n  unresolved in cold body: {bad:?}",
            name = bad[0],
        ));
    }

    /// Collect every `Expr::Identifier` left in a statement (post-rewrite).
    fn collect_remaining_idents(stmt: &Statement, out: &mut Vec<String>) {
        use crate::ast::*;
        match stmt {
            Statement::Let { expr, .. } => {
                if let Some(e) = expr {
                    Self::collect_idents_in_expr(e, out);
                }
            }
            Statement::Expression(e)
            | Statement::Term(Some(e))
            | Statement::Tail(e)
            | Statement::EndProgram(Some(e)) => Self::collect_idents_in_expr(e, out),
            Statement::Assign(lhs, rhs) => {
                Self::collect_idents_in_expr(lhs, out);
                Self::collect_idents_in_expr(rhs, out);
            }
            Statement::Guarded(cond, body) => {
                Self::collect_idents_in_expr(cond, out);
                for s in body {
                    Self::collect_remaining_idents(s, out);
                }
            }
            _ => {}
        }
    }

    /// Collect every `Expr::Identifier` in an expression tree.
    fn collect_idents_in_expr(expr: &Expr, out: &mut Vec<String>) {
        use crate::ast::*;
        match expr {
            Expr::Identifier(name) => out.push(name.clone()),
            Expr::Call(_, args, _) => {
                for a in args {
                    Self::collect_idents_in_expr(a, out);
                }
            }
            Expr::BinaryOp(_, l, r) => {
                Self::collect_idents_in_expr(l, out);
                Self::collect_idents_in_expr(r, out);
            }
            Expr::UnaryOp(_, e) | Expr::Deref(e) | Expr::AddrOf(e) => {
                Self::collect_idents_in_expr(e, out);
            }
            // Cast's target is a Type, not an expr — only the inner is walked.
            Expr::Cast(inner, _) => Self::collect_idents_in_expr(inner, out),
            Expr::Field(obj, _) | Expr::Index(obj, _) => Self::collect_idents_in_expr(obj, out),
            Expr::Block(stmts) => {
                for s in stmts {
                    Self::collect_remaining_idents(s, out);
                }
            }
            Expr::List(elems) | Expr::Tuple(elems) => {
                for e in elems {
                    Self::collect_idents_in_expr(e, out);
                }
            }
            _ => {}
        }
    }

    pub(super) fn emit_transaction(
        &mut self,
        out: &mut String,
        spec: TransactionEmitSpec<'_>,
        name: &str,
        range_meta: &mut Vec<String>,
    ) {
        let txn: &crate::ast::Transaction = spec.txn;
        // 2026-11-12 (H5 phase A): the caller supplies the txn's HIR body
        // (unique top-level txns only — duplicates/members get None and fall
        // back to AST). Replaces the backend-wide `hir_stmt_bodies` map.
        let hir_body = spec.hir_body;
        // 2026-11-12 (H5 phase C): the HIR body emits directly through the
        // statement seam — no AST substitution, no reconstruction. The pair
        // check validates slot alignment; on drift the plain AST body emits
        // as before (`BRIEV_HIR_EMIT=0` opts out entirely).
        // 2026-11-14 (A/B byte-identity): pair walk in both modes — see
        // `emit_definition`.
        let pair_hir: Option<&[crate::hir::stmt::HirStmt]> =
            super::emit_hir_stmt::hir_sourced_body(self, hir_body, &txn.body);
        let has_output = txn.output_type.is_some() || !txn.outputs.is_empty();
        // 2026-09-14 (machine-entry plan): non-reactive txns are CALLABLES —
        // bare-name emission for ALL of them, not just param/output ones.
        // Zero-param/void callables previously fell through to the reactive
        // wrapper (@txn_<name>), while call sites emitted @<name> — the call
        // referenced an undefined symbol.
        if !txn.is_reactive {
            self.emit_callable_txn(out, txn, name, pair_hir);
            return;
        }
        // 2026-07-27: Set txn_name for per-function arena gating.
        self.fun.txn_name = name.to_string();
        // SPEC §2.4: `approx` on the reactive node licenses its float ops.
        self.fun
            .set_callable_float_licence(FloatLicence::from_names(
                txn.modifiers.iter().map(|m| m.name.as_str()),
            ));
        self.fun.destination_owner = Some(format!("txn:{name}"));
        self.fun.item_post = Some(txn.contract.post_condition.clone());
        self.fun.pending_cleanup.clear();
        // 2026-10-05 (json.bv): the local-binding caches are PER-FUNCTION.
        // A reactive node body resolved a match binding through a stale
        // `last_val_temps`/`let_bindings` entry left by a PRIOR callable txn
        // (parse_str_chars) — the node referenced a register defined in
        // another function (`use of undefined value '%t295'`). clear_locals
        // clears these; the reactive path must too.
        self.fun.clear_locals();
        // Reactive nodes are reactor-threaded and always take `%state`; do
        // not inherit the previous callable txn's stateless-body decision.
        self.fun.stateless_body = false;
        // 2026-12-16 (#270): the release barrier publishes eligibility, not
        // guard inputs. A body can use the dispatch decision without
        // reloading the values that the sampler observed before release.
        let check_live_precondition = self.ctx.thread_plan.ordered_guards.is_empty();
        self.ctx.range_bounds = if check_live_precondition {
            Self::extract_ranges_with_constants(&txn.contract.pre_condition, &self.ctx.constants)
        } else {
            Default::default()
        };
        self.ctx.field_to_meta_idx.clear();
        self.ctx.idx_to_field_name.clear();
        for (name, &idx) in &self.ctx.field_index_map {
            self.ctx.idx_to_field_name.insert(idx, name.clone());
        }
        // 2026-08-01: A contract-derived !range is only sound for fields that
        // no node body writes. The range is extracted from the *precondition*
        // (e.g. [tick < 1] ⇒ tick ∈ [MIN, 1)), but emit_state_load attaches it
        // to EVERY load of the field — including the dispatch-loop guard that
        // re-reads state each tick. If the node body writes tick = 1, the value
        // leaves the range on the next iteration, which is UB in LLVM semantics;
        // clang then assumes the guard always fires and the reactor never
        // converges (observed: format-demo infinite loop). The write_set (computed
        // once in the transition graph) is the exact guard: if no node writes the
        // field, the precondition range is loop-invariant and sound. Type-driven
        // ranges below are still emitted for written fields — a UInt8 field holds
        // [0, 256) by type construction regardless of writes.
        let written_fields = self
            .ctx
            .transition_graph
            .as_ref()
            .map(|g| {
                g.nodes
                    .iter()
                    .flat_map(|n| n.write_set.iter().cloned())
                    .collect::<HashSet<String>>()
            })
            .unwrap_or_default();
        for (f, &(lo, hi)) in &self.ctx.range_bounds {
            if hi < i64::MAX && !written_fields.contains(f) {
                // 2026-07-18: Offset by 50 to avoid collision with TBAA metadata nodes
                // (!0 through ~!20). LLVM metadata IDs must be unique across the module.
                // 2026-08-01: bounds emitted in the field's LLVM integer width
                // (range metadata must match the load type — see emit_range_metadata).
                let field_llvm = self
                    .ctx
                    .field_types
                    .get(self.ctx.field_index_map.get(f).copied().unwrap_or(0))
                    .cloned()
                    .unwrap_or_else(|| "i64".to_string());
                if let Some(mi) = Self::emit_range_metadata(
                    range_meta,
                    &field_llvm,
                    lo,
                    hi,
                    &mut self.ctx.metadata_counter,
                ) {
                    self.ctx.field_to_meta_idx.insert(f.clone(), mi);
                }
            }
        }
        // 2026-07-04: Type-driven !range for narrow integer types.
        // The type universe provides byte size information for each type.
        // Types with known ranges (UInt8, UInt16, UInt32, Int8, Char) get
        // automatic !range metadata on their field loads — no contract
        // precondition required. This is information the type system
        // provides for free that LLVM uses to eliminate bounds checks.
        if let Some(ref universe) = self.ctx.type_universe {
            for (field_name, &idx) in &self.ctx.field_index_map {
                let briev_ty = self.ctx.field_briev_types.get(idx);
                let Some(briev_ty) = briev_ty else {
                    continue;
                };
                let Some(range_bounds) = Self::type_driven_range(universe, briev_ty) else {
                    continue;
                };
                // Only add if no contract-driven range already exists
                // (contract ranges are tighter and take priority).
                if !self.ctx.field_to_meta_idx.contains_key(field_name) {
                    // 2026-07-18: Offset by 50 to avoid TBAA node collision.
                    // 2026-08-01: bounds emitted in the field's LLVM width —
                    // `!{ i64 0, i64 256 }` on a load i8 (Bool/UInt8/Int8)
                    // crashes clang. Skip when the bound is vacuous for the
                    // storage type (e.g. 256 does not fit i8).
                    let field_llvm = self
                        .ctx
                        .field_types
                        .get(idx)
                        .cloned()
                        .unwrap_or_else(|| "i64".to_string());
                    if let Some(mi) = Self::emit_range_metadata(
                        range_meta,
                        &field_llvm,
                        range_bounds.0,
                        range_bounds.1,
                        &mut self.ctx.metadata_counter,
                    ) {
                        self.ctx.field_to_meta_idx.insert(field_name.clone(), mi);
                    }
                }
            }
        }
        // Resolve #inline / #?inline directives from transaction modifiers.
        // #inline forces alwaysinline regardless of cycles.
        // #?inline emits inlinehint (safe with cycles).
        // If neither, fall back to cycle-based alwaysinline.
        let alwaysinline = {
            let dirs = super::directive::resolve_directives(
                &txn.modifiers,
                super::directive::DirectiveCtx::Transaction,
            );
            let inline_attr = dirs.iter().find_map(|e| {
                if let super::directive::DirectiveEffect::FunctionAttribute(a) = e {
                    Some(a.as_str())
                } else {
                    None
                }
            });
            // Emit remarks for speculative #?inline directives.
            if txn
                .modifiers
                .iter()
                .any(|m| m.name == "inline" && m.name.starts_with('?'))
            {
                let remark = match inline_attr {
                    Some("inlinehint") => super::directive::OptimizationRemark::applied(
                        "inline",
                        format!("inlinehint applied to txn '{}'", name),
                    ),
                    _ => super::directive::OptimizationRemark::skipped(
                        "inline",
                        "inlinehint not applicable for this context".to_string(),
                    ),
                };
                self.push_remark(remark);
            }
            match inline_attr {
                Some("alwaysinline") => " alwaysinline",
                Some("inlinehint") => " inlinehint",
                _ => {
                    if !self.ctx.has_cycles {
                        // 2026-10-16 (cpp-vs-briev P2, flaw 2): the frontend's
                        // weighted node-inline decision gates the fallback —
                        // oversized node bodies stay real functions (LLVM 17's
                        // greedy regalloc segfaults on the whole-program-
                        // inlined shape at -O2/-O3). Explicit directives above
                        // always win.
                        match self.ctx.node_inline_decisions.get(name) {
                            Some(crate::analysis::inline_cost::InlineDecision::AlwaysInline) => {
                                " alwaysinline"
                            }
                            _ => "",
                        }
                    } else {
                        ""
                    }
                }
            }
        };
        // 2026-07-28: Phase H.0 — Emit function-level attributes from attr metadata.
        // Iterates over txn.metadata (sorted for deterministic IR), converts each
        // PropertyValue to a string, and looks up the LLVM IR attribute via the
        // MetadataRegistry. The registry's wildcard pattern "*" matches any value.
        let meta_attrs: String = {
            let registry = &self.ctx.metadata_registry;
            let mut attrs = String::new();
            let mut keys: Vec<&String> = txn.metadata.keys().collect();
            keys.sort();
            for key in keys {
                let v = &txn.metadata[key];
                let value_str = match v {
                    crate::ast::PropertyValue::Bool(b) => {
                        if *b {
                            "true".to_string()
                        } else {
                            "false".to_string()
                        }
                    }
                    crate::ast::PropertyValue::Int(n) => n.to_string(),
                    crate::ast::PropertyValue::Float(f) => f.to_string(),
                    crate::ast::PropertyValue::String(s) => s.clone(),
                    crate::ast::PropertyValue::Identifier(s) => s.clone(),
                    _ => continue,
                };
                if let Some(llvm_attr) = registry.llvm_function_attr(key, &value_str) {
                    attrs.push(' ');
                    attrs.push_str(llvm_attr);
                }
            }
            // 2026-11-08 (P1) NOTE: `approx`/`exact` are consumed by the
            // frontend fold-lane decision and disclosed in diagnostics; they
            // do NOT emit LLVM function attributes. The registry's
            // `associative`/`fp_math` mappings are INSTRUCTION fast-math
            // flags (`reassoc`/`fast`), and emitting them here as bare
            // function attributes produces invalid IR (verified: clang
            // rejects `define ... #0 reassoc fast`). The `attr` metadata path
            // above has the same latent flaw when those keys are used —
            // BUGS.md 2026-11-08.
            attrs
        };
        // 2026-07-27: txn_attr for assume_action path (no outlining — rare path).
        // The non-assume_action path below computes its own attr from reordered body.
        let txn_attr = "#0";

        // ── Helper: collect identifiers from a statement ────────────────
        /// 2026-07-28: Check if an expression references the named induction variable.
        fn get_induction_var_name(e: &Expr, var: &str) -> Option<String> {
            match e {
                Expr::Identifier(name) if name == var => Some(name.clone()),
                Expr::BinaryOp(_, lhs, rhs) => {
                    get_induction_var_name(lhs, var).or_else(|| get_induction_var_name(rhs, var))
                }
                Expr::UnaryOp(_, inner) => get_induction_var_name(inner, var),
                _ => None,
            }
        }
        fn collect_let_names(stmt: &Statement, names: &mut Vec<String>) {
            match stmt {
                Statement::Let {
                    name, names: extra, ..
                } => {
                    names.push(name.clone());
                    for n in extra {
                        names.push(n.clone());
                    }
                }
                Statement::Guarded(_, body) => {
                    for s in body {
                        collect_let_names(s, names);
                    }
                }
                Statement::Block(body) => {
                    for s in body {
                        collect_let_names(s, names);
                    }
                }
                _ => {}
            }
        }
        fn has_ffi_call(stmt: &Statement, observable: &std::collections::HashSet<String>) -> bool {
            match stmt {
                Statement::Let { expr: Some(e), .. } => is_ffi_call(e, observable),
                Statement::Expression(e) => is_ffi_call(e, observable),
                Statement::Term(Some(e)) | Statement::EndProgram(Some(e)) | Statement::Tail(e) => {
                    is_ffi_call(e, observable)
                }
                Statement::Assign(_, e) => is_ffi_call(e, observable),
                Statement::Guarded(_, body) => body.iter().any(|s| has_ffi_call(s, observable)),
                Statement::Block(body) => body.iter().any(|s| has_ffi_call(s, observable)),

                _ => false,
            }
        }
        fn is_ffi_call(expr: &Expr, observable: &std::collections::HashSet<String>) -> bool {
            match expr {
                Expr::Call(name, _, _) => {
                    !name.ends_with('#')
                    // 2026-07-28: Observable intrinsics (Print#, Malloc#, etc.)
                    // also need outlining — they create memory barriers in guard
                    // bodies even though they're not FFI calls. Check the intrinsic
                    // signature's observable flag to distinguish from inert intrinsics
                    // like Add#, Sub#, etc.
                    || crate::intrinsic_signatures::get_intrinsic_signature(name)
                        .map_or(false, |sig| sig.observable)
                    // 2026-08-04 (out-observability plan): a call to an `out`
                    // defn/txn is an observable boundary — it must be outlined
                    // out of guard bodies (same memory-barrier rationale as the
                    // observable intrinsics) and survive DCE.
                    || observable.contains(name)
                }
                Expr::Block(stmts) => stmts.iter().any(|s| has_ffi_call(s, observable)),
                _ => false,
            }
        }
        // 2026-08-18 (Phase E, HashMap surface): a guard body may be outlined
        // into a cold function ONLY if it is a pure scalar read of its captured
        // idents. The cold function has no `%state` param — every state access
        // must flow through the rewritten idents — and it CANNOT write state
        // (a rewritten `done = true` would store to the param copy and vanish).
        // Member calls inline member bodies that read POOLED columns via
        // `%state`, so any method call, reflection, index, tuple, block,
        // if/match, or foreach in the guard body defeats outlining. The one
        // supported shape is `println!(sum)`-style FFI/observable prints over
        // scalar idents (and `let`-derived scalars).
        fn outlinable_expr(expr: &Expr) -> bool {
            match expr {
                Expr::Identifier(_)
                | Expr::Quoted(_)
                | Expr::Decimal(_)
                | Expr::Char(_)
                | Expr::TaggedLiteral(_, _)
                | Expr::TaggedQuotedLiteral(_, _)
                | Expr::Bool(_)
                | Expr::Float(_) => true,
                Expr::Call(_, args, _) | Expr::PluginIntercept { args, .. } => {
                    args.iter().all(outlinable_expr)
                }
                Expr::BinaryOp(_, lhs, rhs) => outlinable_expr(lhs) && outlinable_expr(rhs),
                Expr::UnaryOp(_, e) => outlinable_expr(e),
                Expr::Cast(inner, _) => outlinable_expr(inner),
                _ => false,
            }
        }
        fn outlinable_stmt(stmt: &Statement) -> bool {
            match stmt {
                Statement::Expression(e) => outlinable_expr(e),
                Statement::Let { expr: Some(e), .. } => outlinable_expr(e),
                Statement::Term(Some(e)) | Statement::EndProgram(Some(e)) | Statement::Tail(e) => {
                    outlinable_expr(e)
                }
                _ => false,
            }
        }
        fn collect_idents(stmt: &Statement, names: &mut Vec<String>) {
            match stmt {
                Statement::Let { expr: Some(e), .. } => collect_expr_idents(e, names),
                Statement::Expression(e) => collect_expr_idents(e, names),
                Statement::Term(Some(e)) | Statement::EndProgram(Some(e)) | Statement::Tail(e) => {
                    collect_expr_idents(e, names)
                }
                Statement::Assign(lhs, rhs) => {
                    collect_expr_idents(lhs, names);
                    collect_expr_idents(rhs, names);
                }
                Statement::Guarded(_, body) => {
                    for s in body {
                        collect_idents(s, names);
                    }
                }
                Statement::Block(body) => {
                    for s in body {
                        collect_idents(s, names);
                    }
                }
                _ => {}
            }
        }
        fn collect_expr_idents(expr: &Expr, names: &mut Vec<String>) {
            match expr {
                Expr::Identifier(name) => {
                    names.push(name.clone());
                }
                Expr::Call(_, args, _) => {
                    for a in args {
                        collect_expr_idents(a, names);
                    }
                }
                Expr::BinaryOp(_, lhs, rhs) => {
                    collect_expr_idents(lhs, names);
                    collect_expr_idents(rhs, names);
                }
                Expr::UnaryOp(_, e) => collect_expr_idents(e, names),
                Expr::Cast(inner, _) => collect_expr_idents(inner, names),
                Expr::Field(obj, _) => collect_expr_idents(obj, names),
                Expr::Index(obj, idx) => {
                    collect_expr_idents(obj, names);
                    collect_expr_idents(idx, names);
                }
                Expr::Block(stmts) => {
                    for s in stmts {
                        collect_idents(s, names);
                    }
                }
                Expr::List(elems) | Expr::Tuple(elems) => {
                    for e in elems {
                        collect_expr_idents(e, names);
                    }
                }
                Expr::Deref(inner)
                | Expr::AddrOf(inner)
                | Expr::IsType(inner, _)
                | Expr::Consume(inner) => collect_expr_idents(inner, names),
                _ => {}
            }
        }

        let assume_action: Option<String> = txn
            .modifiers
            .iter()
            .find(|m| m.name == "assume_shape")
            .and_then(|m| {
                m.value.as_ref().and_then(|v| {
                    if let Expr::Quoted(bytes) = v {
                        Some(String::from_utf8_lossy(bytes).to_string())
                    } else {
                        None
                    }
                })
            })
            .and_then(|v| {
                let parts: Vec<&str> = v.splitn(2, ", ").collect();
                if parts.len() == 2 {
                    let action = parts[1].trim();
                    if action == "run" || action == "exit" {
                        Some(action.to_string())
                    } else {
                        Some("escape".to_string())
                    }
                } else {
                    Some("escape".to_string())
                }
            });

        // 2026-07-31: Phase 3 (§8.5-E5) — the unconditional `br i1 true, label
        // %body, label %rollback` made the rollback block (and its
        // exit/run/escape action handling) unreachable dead code; both removed.
        // The assume_shape modifier still selects this emission path.
        if assume_action.is_some() {
            // 2026-07-17: Use @txn_<name> prefix so call sites in emit_ssa_loop
            // and emit_folded_multi_main can reference the function (they call
            // @txn_{name}). Without this, the definition is @<name> but the
            // call is @txn_<name> — undefined reference error at link time.
            // 2026-09-07: reset cur_block — a fresh function has no current
            // block; the previous function's label is not a valid predecessor.
            self.fun.cur_block = None;
            writeln!(
                out,
                "define void @txn_{}({}) local_unnamed_addr {}{}{} {{",
                name, self.ctx.state_ptr_param, txn_attr, alwaysinline, meta_attrs
            )
            .ok();
            writeln!(out, "  entry:").ok();
            // Arena for body emission — same rationale as the standard path:
            // the reactor dispatch calls @txn_name as a separate function,
            // so arena allocas must live here, not in main().
            self.emit_arena_init(out, "  ");
            // 2026-06-28: Do NOT reset txn_counter here — this emits into the
            // existing @main() function. Resetting would produce duplicate
            // %t{N} registers across inlined transactions, violating SSA.
            // The counter keeps incrementing across all inlined transactions.
            // 2026-10-16 (S4): resets + the reassigned-let predeclare (flaw 4)
            // live in the shared prologue.
            self.emit_body_prologue(
                out,
                &txn.body,
                PrologueOpts {
                    reset_ssa_caches: true,
                    clear_locals: true,
                    reset_callable_flag: true,
                    reset_terminated: true,
                    ..Default::default()
                },
                pair_hir.map(|hir| (hir, txn.parameters.as_slice())),
            );
            self.fun.returns_i64 = false;
            self.fun.fn_ret_ty = "void".to_string();
            // 2026-10-21 (pointer provenance): seed the txn's Ptr-field cache
            // once at entry. Otherwise each load of the same Ptr state field
            // inside the loop produces a distinct inttoptr, and LTO can treat
            // a sibling-defn load/store through those pointers as non-aliasing.
            self.preload_state_ptr_fields(out);
            if check_live_precondition && !matches!(txn.contract.pre_condition, Expr::Bool(true)) {
                self.emit_precondition_check(out, &txn.contract.pre_condition, "  ");
            }
            // 2026-07-29: Statement reordering removed — proven counterproductive.
            // LLVM's scheduler does this better within each basic block.
            // 2026-11-12 (H5 phase C): the txn body loop walks the pair — pure
            // inserts flush natively before each source slot; the paired HIR
            // statement emits natively with the SOURCE statement as splice.
            // Without a valid pair this is the plain AST walk; the HIR
            // statement at the same index still attempts native emission
            // first, exactly as before the pair seam existed.
            let mut hi = 0usize;
            for s in txn.body.iter() {
                if self.fun.terminated {
                    break;
                }
                if let Some(pair) = pair_hir {
                    if let Some(reg) =
                        super::emit_hir_stmt::emit_pending_inserts(self, out, pair, &mut hi, "  ")
                    {
                        self.fun.last_expr_reg = Some(reg.name);
                        self.fun.last_expr_ty = Some(reg.ty.clone());
                        continue;
                    }
                }
                let hir_stmt = pair_hir.and_then(|p| p.get(hi));
                if let Some(reg) =
                    super::emit_hir_stmt::emit_body_statement(self, out, hir_stmt, s, "  ")
                {
                    self.fun.last_expr_reg = Some(reg.name);
                    self.fun.last_expr_ty = Some(reg.ty.clone());
                }
                hi += usize::from(hir_stmt.is_some());
            }
            if let Some(pair) = pair_hir {
                while !self.fun.terminated {
                    match super::emit_hir_stmt::emit_pending_inserts(self, out, pair, &mut hi, "  ")
                    {
                        Some(reg) => {
                            self.fun.last_expr_reg = Some(reg.name);
                            self.fun.last_expr_ty = Some(reg.ty.clone());
                        }
                        None => break,
                    }
                }
            }
            // 2026-08-09 (Phase 10): a fallthrough exit runs registered defers.
            self.flush_defer_cleanup(out, "  ");
            if !self.fun.terminated {
                self.emit_beginprogram_goal_check(out, txn);
                self.emit_arena_fini(out, "  ");
                // 2026-08-01 (D2): garbage scheduling — a non-loop transaction
                // that is a heap-backed field's last consumer frees it after
                // its body. The free fires exactly once, after the body (the
                // reactor fires the node once).
                if let Some(fields) = self.ctx.global_free_after.get(name).cloned() {
                    self.emit_scheduled_frees(out, &fields);
                }
                writeln!(out, "  ret void").ok();
            } else if let Some(fields) = self.ctx.global_free_after.get(name) {
                // 2026-08-06 (diagnostics): the body ended in `term`, so the
                // free block above is skipped and the scheduled frees are
                // never emitted — the heap fields leak. (A free inside the
                // body would be a use-after-free for a node the reactor fires
                // more than once, so the skip is the conservative choice.)
                for f in fields {
                    self.warnings.push(format!(
                        "warning: heap state field '{}' is provably dead after '{}' but \
                         the node ends in a term — the planned free has no sound emission \
                         point and the field will leak",
                        f, name
                    ));
                }
            }
            writeln!(out, "}}").ok();
        } else {
            // 2026-07-29: Statement reordering removed — proven counterproductive.
            // Use body directly (reordering removed 2026-07-29).
            // The `reordered` alias preserves existing code patterns below.
            let body = &txn.body;
            let reordered = body;
            // 2026-07-27: Three-category outlining — identifiers can be state
            // fields (GEP+load), let bindings (lookup at emission time), or
            // compile-time constants (ctx.constants). Only `Unknown` blocks
            // outlining. This lets ring_buffer (references CAP) and nbody
            // (references energy) get #11 = memory(argmem: readwrite).
            #[derive(Debug, Clone)]
            enum ParamSrc {
                StateField(usize),
                LetBinding(String),   // LLVM type string ("float" or "i64")
                Constant(Expr, Type), // value expression + Briev type
            }
            // Scan body for FFI guards that can be outlined.
            let outlined_info: Vec<(usize, String, Vec<(String, String, ParamSrc)>)> = {
                let mut ffi_guard_indices: Vec<usize> = Vec::new();
                let mut guard_bodies: Vec<&[Statement]> = Vec::new();
                for (ri, s) in reordered.iter().enumerate() {
                    if let Statement::Guarded(_, body) = s {
                        // 2026-08-18: only PURE scalar-read guard bodies may be
                        // outlined — see outlinable_stmt above. A mutating or
                        // member-calling guard must stay inline (the cold copy
                        // would reference the undefined `%state` or lose writes).
                        //
                        // 2026-11-18 (issue #7, Phase 3): the body must be a
                        // SINGLE statement. Multi-statement bodies with local
                        // `let`s are a silent-zero shape: `outlinable_stmt`
                        // returns true for a `Let` whose expr is outlinable, so
                        // a body like { let u = -a; let c = a as Int;
                        // endprogram Print#(u + c); } passes the gate — but the
                        // cold-function emission (reassigned_lets cleared,
                        // let_bindings reset, no body-local-let registration)
                        // drops the let bindings: the IR computes (-a) + a
                        // instead of u + c, and `c` silently becomes 0. The
                        // Phase 1 post-outline validation caught this live
                        // (`c` is neither a `__cp_` param nor a module global).
                        // The supported shape (per outlinable_expr's own
                        // comment) is a single `println!(sum)`-style observable
                        // over scalar idents; multi-statement guard bodies were
                        // never a supported shape and now stay inline (correct,
                        // reads %state directly).
                        if body.len() == 1
                            && body
                                .iter()
                                .any(|s| has_ffi_call(s, &self.ctx.observable_names))
                            && body.iter().all(outlinable_stmt)
                        {
                            ffi_guard_indices.push(ri);
                            guard_bodies.push(body);
                        }
                    }
                }
                let mut can_outline_all = true;
                let mut param_sets: Vec<Vec<(String, String, ParamSrc)>> = Vec::new();
                // Collect let-names defined in the txn body before each guard
                // (pre-scan: which identifiers are let bindings?)
                let mut txn_let_names: Vec<String> = Vec::new();
                let mut txn_let_types: std::collections::HashMap<String, String> =
                    std::collections::HashMap::new();
                for s in reordered.iter() {
                    collect_let_names(s, &mut txn_let_names);
                    if let Statement::Let {
                        name, ty: Some(t), ..
                    } = s
                    {
                        // 2026-07-31: Phase 3 (§8.4) — float let-param LLVM type
                        // derived from Float protocol membership + byte width
                        // (4 → float, 8 → double) instead of the type-name match.
                        // The casting graph's Fixed("float") for the Float
                        // category doesn't distinguish Float64, so width is read
                        // from the universe bytes. Other widths (e.g. BFloat)
                        // stay i64, matching the prior name-based behavior.
                        let llvm_ty = if self.is_protocol_member(t, "Float") {
                            let bytes = self
                                .ctx
                                .type_universe
                                .as_ref()
                                .and_then(|u| t.universe_key().and_then(|k| u.get(k)))
                                .map(|rt| rt.bytes)
                                .unwrap_or(4);
                            if bytes == 8 {
                                "double"
                            } else if bytes == 4 {
                                "float"
                            } else {
                                "i64"
                            }
                        } else {
                            "i64"
                        };
                        txn_let_types.insert(name.clone(), llvm_ty.to_string());
                    }
                }
                txn_let_names.sort();
                txn_let_names.dedup();
                for body in &guard_bodies {
                    // 2026-08-22 (Phase 3b): a USER CALL inside the outlined
                    // body marshals `ptr %state` as its first argument — the
                    // cold function has no %state param, so outlining would
                    // emit a reference to an undefined value. Leave such
                    // guards inline (intrinsics/FFI calls are unaffected).
                    fn expr_has_user_call(
                        e: &Expr,
                        frgn: &std::collections::HashMap<String, crate::ast::ForeignSignature>,
                    ) -> bool {
                        match e {
                            Expr::Call(name, args, _) => {
                                (!name.ends_with('#') && !frgn.contains_key(name.as_str()))
                                    || args.iter().any(|a| expr_has_user_call(a, frgn))
                            }
                            Expr::BinaryOp(_, l, r) => {
                                expr_has_user_call(l, frgn) || expr_has_user_call(r, frgn)
                            }
                            Expr::UnaryOp(_, x) => expr_has_user_call(x, frgn),
                            Expr::Cast(x, _) => expr_has_user_call(x, frgn),
                            Expr::Field(o, _) => expr_has_user_call(o, frgn),
                            Expr::Index(o, i) => {
                                expr_has_user_call(o, frgn) || expr_has_user_call(i, frgn)
                            }
                            Expr::List(es) | Expr::Tuple(es) => {
                                es.iter().any(|x| expr_has_user_call(x, frgn))
                            }
                            Expr::Deref(x)
                            | Expr::AddrOf(x)
                            | Expr::IsType(x, _)
                            | Expr::Consume(x) => expr_has_user_call(x, frgn),
                            _ => false,
                        }
                    }
                    let stmt_has = body.iter().any(|stmt| match stmt {
                        Statement::Let { expr: Some(e), .. }
                        | Statement::Expression(e)
                        | Statement::Term(Some(e))
                        | Statement::Tail(e)
                        | Statement::EndProgram(Some(e)) => {
                            expr_has_user_call(e, &self.ctx.frgn_map)
                        }
                        Statement::Assign(_, r) => expr_has_user_call(r, &self.ctx.frgn_map),
                        _ => false,
                    });
                    if stmt_has {
                        can_outline_all = false;
                        break;
                    }
                    let mut idents: Vec<String> = Vec::new();
                    let mut local_lets: Vec<String> = Vec::new();
                    for stmt in *body {
                        collect_idents(stmt, &mut idents);
                        collect_let_names(stmt, &mut local_lets);
                    }
                    idents.sort();
                    idents.dedup();
                    local_lets.sort();
                    local_lets.dedup();
                    idents.retain(|i| !local_lets.contains(i));
                    let mut params: Vec<(String, String, ParamSrc)> = Vec::new();
                    for ident in &idents {
                        if let Some(&idx) = self.ctx.field_index_map.get(ident) {
                            // Ptr<T> fields are stored as i64 in %State (opaque handles).
                            // Float fields use the native float type. All others use i64.
                            let briev_ty = self
                                .ctx
                                .field_briev_types
                                .get(idx)
                                .cloned()
                                .unwrap_or(Type::int());
                            // 2026-07-31 (A4): aggregate (array) fields cannot be
                            // outlined as scalar cold-function params — the guard
                            // must stay inline so it reads them via the %State GEP.
                            if matches!(briev_ty, Type::Vector(_, _)) {
                                can_outline_all = false;
                                break;
                            }
                            let llvm_ty = if matches!(briev_ty, Type::Ptr(_)) {
                                "i64".to_string()
                            } else {
                                self.llvm_type(&briev_ty)
                            };
                            params.push((ident.clone(), llvm_ty, ParamSrc::StateField(idx)));
                        } else if txn_let_names.contains(ident) {
                            let llvm_ty = txn_let_types
                                .get(ident)
                                .cloned()
                                .unwrap_or_else(|| "i64".to_string());
                            params.push((
                                ident.clone(),
                                llvm_ty.clone(),
                                ParamSrc::LetBinding(llvm_ty),
                            ));
                        } else if let Some((const_ty, val_expr)) =
                            self.ctx.constants.get(ident.as_str())
                        {
                            // 2026-07-31: Phase 3 (§8.4) — the old `== "Float" →
                            // "float"` special case is redundant: llvm_type(Float)
                            // already resolves to "float" via the casting graph,
                            // so the const param LLVM type is derived uniformly.
                            let llvm_ty = self.llvm_type(const_ty);
                            params.push((
                                ident.clone(),
                                llvm_ty,
                                ParamSrc::Constant(val_expr.clone(), const_ty.clone()),
                            ));
                        } else {
                            can_outline_all = false;
                            break;
                        }
                    }
                    if !can_outline_all {
                        break;
                    }
                    if !params.is_empty() {
                        param_sets.push(params);
                    }
                }
                if !can_outline_all {
                    Vec::new()
                } else {
                    ffi_guard_indices
                        .into_iter()
                        .zip(param_sets.into_iter())
                        .enumerate()
                        .map(|(ci, (ri, params))| (ri, format!("txn_{}_cold_{}", name, ci), params))
                        .collect()
                }
            };
            let local_outlined = !outlined_info.is_empty();
            let mut local_txn_attr = if local_outlined {
                "#11".to_string()
            } else {
                txn_attr.to_string()
            };
            // 2026-07-28: Dense matrix detection — if #11 would be selected but
            // the txn has dense cross-field float computation (cross-per-field > 8),
            // force #0 = memory(readwrite) instead. LLVM's auto-vectorizer creates
            // expensive wide vectors (<12 x float>) for dense matrices that cause
            // register spilling — the kalman 3.5x regression.
            // 2026-07-31: Phase 2 — the measurement is computed once in the
            // frontend (src/analysis/density.rs, plan §7.1) instead of re-counting
            // cross ops here. The frontend version FIXES the old metric's gap:
            // count_cross_float_ops_in_expr ignored its _all_idents set, so int-only
            // counter arithmetic inflated the count. Only txns with dense cross-field
            // FLOAT computation downgrade.
            // 2026-07-31: Phase 3 (§8.1) — the threshold comes from
            // config/targets.dbvl `dense_compute_density` (default 4.0).
            if local_txn_attr == "#11" {
                if let Some(d) = self.ctx.density.get(name) {
                    let threshold =
                        crate::config_tuning::target_settings_for(&self.ctx.target_triple)
                            .dense_compute_density;
                    if d.float_idents > 4 && d.per_field > threshold {
                        local_txn_attr = "#0".to_string();
                    }
                }
            }

            // Emit the txn function. An accel body's CPU path is emitted as
            // @txn_<name>_cpu; @txn_<name> becomes the dispatch wrapper the
            // reactor calls (2026-08-06, accel plan).
            let is_accel = self.accel_kernel_idx.contains_key(name);
            let cpu_name = if is_accel {
                format!("txn_{}_cpu", name)
            } else {
                format!("txn_{}", name)
            };
            // 2026-09-07: reset cur_block for the fresh function.
            self.fun.cur_block = None;
            writeln!(
                out,
                "define void @{}({}) local_unnamed_addr {}{}{} {{",
                cpu_name, self.ctx.state_ptr_param, local_txn_attr, alwaysinline, meta_attrs
            )
            .ok();
            writeln!(out, "  entry:").ok();
            // 2026-10-16 (S4): resets + the reassigned-let predeclare (flaw 4)
            // live in the shared prologue; arena init stays between it and the
            // precondition check, matching the pre-S4 emission order.
            self.emit_body_prologue(
                out,
                &txn.body,
                PrologueOpts {
                    reset_ssa_caches: true,
                    clear_locals: true,
                    reset_callable_flag: true,
                    reset_return_state: true,
                    reset_terminated: true,
                    ..Default::default()
                },
                pair_hir.map(|hir| (hir, txn.parameters.as_slice())),
            );
            self.preload_state_ptr_fields(out);
            self.emit_arena_init(out, "  ");
            if check_live_precondition && !matches!(txn.contract.pre_condition, Expr::Bool(true)) {
                self.emit_precondition_check(out, &txn.contract.pre_condition, "  ");
            }
            // Emission loop with guard substitution
            for (ri, s) in reordered.iter().enumerate() {
                if self.fun.terminated {
                    break;
                }
                if let Some((_, cold_name, params)) =
                    outlined_info.iter().find(|(idx, _, _)| *idx == ri)
                {
                    if let Statement::Guarded(cond, _) = s {
                        let cond_reg = self.emit_expr(out, cond, "  ");
                        let label_n = self.fun.txn_counter;
                        self.fun.txn_counter += 1;
                        let then_lbl = format!("guard.then{}", label_n);
                        let end_lbl = format!("guard.end{}", label_n);
                        let cond_i1 = if cond_reg.ty == Type::bool_() {
                            let b = self.fun.gen_reg();
                            writeln!(out, "  {} = trunc i8 {} to i1", b, cond_reg.name).ok();
                            b
                        } else {
                            cond_reg.name.clone()
                        };
                        // 2026-07-27: Compute !prof branch weights from guard
                        // condition and postcondition bound. For a modulo condition
                        // like `count % N == C` with postcondition `[count == total]`,
                        // the guard fires `ceil(total / N)` times out of `total`.
                        let prof_meta = {
                            // 2026-07-28: Extended !prof computation — uses transition graph
                            // data (bounded_pre, increments) and iter_bounds for more precise
                            // weights. Falls back to postcondition + modulo analysis.
                            let txn_name = name;
                            let bounded_pre = self
                                .ctx
                                .transition_graph
                                .as_ref()
                                .and_then(|tg| tg.nodes.iter().find(|n| n.name == txn_name))
                                .and_then(|n| n.bounded_pre.as_ref());
                            let increment = self
                                .ctx
                                .transition_graph
                                .as_ref()
                                .and_then(|tg| tg.nodes.iter().find(|n| n.name == txn_name))
                                .and_then(|n| n.increments.as_ref());
                            let iter_bound = self.ctx.iter_bounds.get(txn_name).copied();

                            // Helper: compute and scale !prof weights
                            // 2026-07-31: Phase 3 (§8.3) — the cap is i32-range
                            // normalization, not a tunable: LLVM branch_weights
                            // are i32, and the cap is a power of two near
                            // i32::MAX / 2 (2^30). Scaling keeps the SUM ≤ cap so
                            // every weight fits i32 with no overflow and minimal
                            // ratio rounding — more precise than the old 1000 cap.
                            let scale_weights =
                                |taken: u64, not_taken: u64| -> Option<(u32, u32)> {
                                    let max_w = 1u64 << 30;
                                    let total = taken + not_taken;
                                    if taken == 0 || not_taken == 0 {
                                        return None;
                                    }
                                    let (wt, wn) = if total <= max_w {
                                        (taken as u32, not_taken as u32)
                                    } else {
                                        let ratio = total as f64 / max_w as f64;
                                        (
                                            (taken as f64 / ratio).ceil() as u32,
                                            (not_taken as f64 / ratio).ceil() as u32,
                                        )
                                    };
                                    if wt > 0 && wn > 0 {
                                        Some((wt, wn))
                                    } else {
                                        None
                                    }
                                };
                            let format_weights = |wt: u32, wn: u32| -> String {
                                format!(", !prof !{{!\"branch_weights\", i32 {}, i32 {}}}", wt, wn)
                            };

                            // Strategy 1: Use transition graph bounded_pre + increments
                            if let (Some(bp), Some(inc), Some(ib)) =
                                (bounded_pre, increment, iter_bound)
                            {
                                let step = inc.delta.unsigned_abs() as u64;
                                // Match guard condition referencing the induction variable
                                let guard_var = match cond {
                                    Expr::BinaryOp(BinaryOpKind::Eq, lhs, _) => {
                                        get_induction_var_name(lhs, &bp.var)
                                    }
                                    _ => None,
                                };
                                if guard_var.is_some() && step > 0 && ib > 0 {
                                    // Extract divisor from modulo: var % N == C
                                    let mod_n = match cond {
                                        Expr::BinaryOp(BinaryOpKind::Eq, lhs, _) => {
                                            match lhs.as_ref() {
                                                Expr::BinaryOp(BinaryOpKind::Mod, _, d) => match d
                                                    .as_ref()
                                                {
                                                    Expr::Decimal(n) if *n > 0 => Some(*n as u64),
                                                    _ => None,
                                                },
                                                _ => None,
                                            }
                                        }
                                        _ => None,
                                    };
                                    if let Some(mn) = mod_n {
                                        // Modulo pattern: count % N == C
                                        let taken = ib / (step * mn);
                                        let not_taken = ib.saturating_sub(taken);
                                        if let Some((wt, wn)) = scale_weights(taken, not_taken) {
                                            format_weights(wt, wn)
                                        } else {
                                            String::new()
                                        }
                                    } else {
                                        // General induction variable constraint:
                                        // Use iter_bound / step as total, guard fires 1 per step
                                        let taken = ib / step;
                                        let not_taken = ib.saturating_sub(taken);
                                        if let Some((wt, wn)) = scale_weights(taken, not_taken) {
                                            format_weights(wt, wn)
                                        } else {
                                            String::new()
                                        }
                                    }
                                } else {
                                    String::new()
                                }
                            } else {
                                // Strategy 2: Postcondition + modulo (original Phase 2)
                                // Extract postcondition bound: [x == N]
                                let post_bound: Option<i64> = (|| {
                                    let (lhs, rhs) = match &txn.contract.post_condition {
                                        Expr::BinaryOp(BinaryOpKind::Eq, l, r) => {
                                            (l.as_ref(), r.as_ref())
                                        }
                                        _ => return None,
                                    };
                                    let n = match rhs {
                                        Expr::Decimal(n) => Some(*n),
                                        Expr::Identifier(id) => {
                                            self.ctx.constants.get(id.as_str()).and_then(
                                                |(_, e)| {
                                                    if let Expr::Decimal(v) = e {
                                                        Some(*v)
                                                    } else {
                                                        None
                                                    }
                                                },
                                            )
                                        }
                                        _ => None,
                                    };
                                    n.filter(|&n| n > 0)
                                })();
                                // Extract modulo divisor from guard condition: x % N == C
                                let mod_div: Option<i64> = (|| {
                                    let lhs = match cond {
                                        Expr::BinaryOp(BinaryOpKind::Eq, l, _) => l.as_ref(),
                                        _ => return None,
                                    };
                                    match lhs {
                                        Expr::BinaryOp(BinaryOpKind::Mod, _, d) => match d.as_ref()
                                        {
                                            Expr::Decimal(n) if *n > 0 => Some(*n),
                                            _ => None,
                                        },
                                        _ => None,
                                    }
                                })();
                                match (post_bound, mod_div) {
                                    (Some(bound), Some(mod_n)) => {
                                        let taken = (bound as f64 / mod_n as f64).ceil() as u64;
                                        let not_taken = (bound as u64).saturating_sub(taken);
                                        // 2026-07-31: Phase 3 (§8.3) — i32-range
                                        // normalization cap, power of two near
                                        // i32::MAX / 2 (see scale_weights above).
                                        let max_w = 1u64 << 30;
                                        let total = taken + not_taken;
                                        let (wt, wn) = if total <= max_w {
                                            (taken as u32, not_taken as u32)
                                        } else {
                                            let ratio = total as f64 / max_w as f64;
                                            (
                                                (taken as f64 / ratio).ceil() as u32,
                                                (not_taken as f64 / ratio).ceil() as u32,
                                            )
                                        };
                                        // Only emit if weights are meaningful
                                        if wt > 0 && wn > 0 {
                                            // First weight = true branch (guard fires, cold),
                                            // second weight = false branch (guard doesn't fire, hot)
                                            format!(
                                                ", !prof !{{!\"branch_weights\", i32 {}, i32 {}}}",
                                                wt, wn
                                            )
                                        } else {
                                            String::new()
                                        }
                                    }
                                    _ => String::new(),
                                }
                            }
                        };
                        writeln!(
                            out,
                            "  br i1 {}, label %{}, label %{}{}",
                            cond_i1, then_lbl, end_lbl, prof_meta
                        )
                        .ok();
                        writeln!(out, "  {}:", then_lbl).ok();
                        // Emit load for each param — handles three cases:
                        // StateField: GEP+load from %state
                        // LetBinding: lookup register from let_bindings table
                        // Constant: emit literal value (Expr::Decimal or Expr::Float)
                        let mut param_regs: Vec<String> = Vec::new();
                        for (p_name, llvm_ty, src) in params {
                            match src {
                                ParamSrc::StateField(idx) => {
                                    let gep_reg = self.fun.gen_reg();
                                    let load_reg = self.fun.gen_reg();
                                    writeln!(out, "    {} = getelementptr inbounds %State, ptr %state, i32 0, i32 {}", gep_reg, idx).ok();
                                    writeln!(
                                        out,
                                        "    {} = load {}, ptr {}",
                                        load_reg, llvm_ty, gep_reg
                                    )
                                    .ok();
                                    param_regs.push(load_reg);
                                }
                                ParamSrc::LetBinding(_) => {
                                    if let Some(reg) = self.fun.let_bindings.get(p_name) {
                                        param_regs.push(reg.clone());
                                    } else {
                                        // Fallback: load from state (may fail)
                                        let fallback = self.fun.gen_reg();
                                        writeln!(out, "    {} = add i64 0, 0", fallback).ok();
                                        param_regs.push(fallback);
                                    }
                                }
                                ParamSrc::Constant(val_expr, _) => {
                                    let const_reg = self.fun.gen_reg();
                                    match val_expr {
                                        Expr::Decimal(v) => {
                                            writeln!(out, "    {} = add i64 0, {}", const_reg, v)
                                                .ok();
                                        }
                                        Expr::Float(v) => {
                                            let hex = crate::backend::llvm::float_to_llvm_hex(*v);
                                            writeln!(
                                                out,
                                                "    {} = bitcast i32 {} to float",
                                                const_reg, hex
                                            )
                                            .ok();
                                        }
                                        _ => {
                                            writeln!(out, "    {} = add i64 0, 0", const_reg).ok();
                                        }
                                    }
                                    param_regs.push(const_reg);
                                }
                            }
                        }
                        let mut typed_args: Vec<String> = Vec::new();
                        // 2026-09-22 (soundness-net catch): the cold function
                        // references `%state` (observable intrinsics like Print#
                        // emit `@__print_int(ptr %state, …)`), so the hidden
                        // state pointer must be threaded as the first arg.
                        typed_args.push("ptr %state".to_string());
                        for (fi, (_, llvm_ty, _)) in params.iter().enumerate() {
                            typed_args.push(format!("{} {}", llvm_ty, param_regs[fi]));
                        }
                        writeln!(
                            out,
                            "    call void @{}({})",
                            cold_name,
                            typed_args.join(", ")
                        )
                        .ok();
                        writeln!(out, "    br label %{}", end_lbl).ok();
                        writeln!(out, "  {}:", end_lbl).ok();
                        self.fun.terminated = false;
                    }
                } else {
                    emit_statement(self, out, s, "  ");
                }
            }
            if !self.fun.terminated {
                // 2026-08-06 (beginprogram plan): clear the entry flag on goal.
                self.emit_beginprogram_goal_check(out, txn);
                self.emit_arena_fini(out, "  ");
            }
            // 2026-08-04 (term-termination-diagnostics): a value-form term in
            // this void txn emits `ret void` itself (terminated=true); guard
            // against emitting a second ret after it.
            if !self.fun.terminated {
                writeln!(out, "  ret void").ok();
            }
            writeln!(out, "}}").ok();

            // 2026-08-06 (accel plan): emit the dispatch wrapper for an accel
            // body (Gpu: device-availability gate; Probe: verdict global).
            if is_accel {
                let has_begin = LlvmBackend::expr_has_beginprogram(&txn.contract.pre_condition);
                self.emit_accel_dispatch_wrapper(out, name, has_begin);
            }

            // Emit cold functions after the txn function
            for (ri, cold_name, fields) in &outlined_info {
                let body = match &reordered[*ri] {
                    Statement::Guarded(_, body) => body.clone(),
                    _ => continue,
                };
                let saved_let_bindings = self.fun.let_bindings.clone();
                let saved_native_parameters = self.fun.native_parameter_slots.clone();
                let saved_let_binding_types = self.fun.let_binding_types.clone();
                let saved_let_original_types = self.fun.let_original_types.clone();
                let saved_reg_float_cache = self.fun.reg_float_cache.clone();
                let saved_reg_type_cache = self.fun.reg_type_cache.clone();
                let saved_reassigned_lets = self.fun.reassigned_lets.clone();
                // 2026-10-16 (flaw 4): cold-guard bodies were emitted with an
                // empty reassigned_lets before the fix; keep their demotion
                // behavior byte-identical (params bind via let_bindings below,
                // not via pre-declaration).
                self.fun.reassigned_lets.clear();
                self.fun.clear_local_bindings();
                self.fun.let_binding_types.clear();
                self.fun.let_original_types.clear();
                self.fun.reg_float_cache.clear();
                self.fun.reg_type_cache.clear();

                // Build param list — register with correct Briev type so that
                // emit_statement uses pointer semantics (inttoptr+GEP+load) rather
                // than vector semantics (extractelement) for Ptr<Int> fields.
                let field_names: Vec<String> = fields.iter().map(|(f, _, _)| f.clone()).collect();
                let cp_names: Vec<String> = fields
                    .iter()
                    .map(|(f_name, _, _)| format!("__cp_{}", f_name))
                    .collect();
                let mut param_sig: Vec<String> = Vec::new();
                for (fi, (f_name, llvm_ty, src)) in fields.iter().enumerate() {
                    param_sig.push(format!("{} %{}", llvm_ty, cp_names[fi]));
                    let briev_ty = match src {
                        ParamSrc::StateField(idx) => self
                            .ctx
                            .field_briev_types
                            .get(*idx)
                            .cloned()
                            .unwrap_or(Type::int()),
                        ParamSrc::LetBinding(llvm_ty) => {
                            if llvm_ty == "float" {
                                Type::float()
                            } else {
                                Type::int()
                            }
                        }
                        ParamSrc::Constant(_, briev_ty) => briev_ty.clone(),
                    };
                    self.fun
                        .let_bindings
                        .insert(cp_names[fi].clone(), format!("%{}", cp_names[fi]));
                    self.fun
                        .let_binding_types
                        .insert(cp_names[fi].clone(), briev_ty.clone());
                    self.fun
                        .let_original_types
                        .insert(cp_names[fi].clone(), briev_ty);
                }
                let cold_sig = if param_sig.is_empty() {
                    self.ctx.state_ptr_param.clone()
                } else {
                    format!("{}, {}", self.ctx.state_ptr_param, param_sig.join(", "))
                };
                writeln!(
                    out,
                    "define void @{}({}) local_unnamed_addr #0 {{",
                    cold_name, cold_sig
                )
                .ok();

                // Rewrite guard body: replace ident references with param names
                self.fun.terminated = false;
                for stmt in &body {
                    if self.fun.terminated {
                        break;
                    }
                    let rewritten = Self::rewrite_stmt_idents(stmt, &field_names, &cp_names);
                    emit_statement(self, out, &rewritten, "  ");
                }
                if !self.fun.terminated {
                    writeln!(out, "  ret void").ok();
                }
                writeln!(out, "}}").ok();
                writeln!(out).ok();

                // 2026-11-18 (issue #7, Phase 1): post-outline validation — every
                // identifier left in the rewritten cold body must be a module
                // global (not a silent-zero rewrite gap). Hard error on a miss.
                self.validate_cold_body_idents(&body, &field_names, &cp_names, &cold_name);

                self.fun.let_bindings = saved_let_bindings;
                self.fun.native_parameter_slots = saved_native_parameters;
                self.fun.let_binding_types = saved_let_binding_types;
                self.fun.let_original_types = saved_let_original_types;
                self.fun.reg_float_cache = saved_reg_float_cache;
                self.fun.reg_type_cache = saved_reg_type_cache;
            }
        }
    }

    fn emit_accel_first_use(out: &mut String, name: &str, forced: bool, n_kernels: usize) {
        writeln!(out, "  %ready = load i32, ptr @briev_accel_ready").ok();
        writeln!(out, "  %need = icmp eq i32 %ready, 0").ok();
        let next = if forced { "accel_gate" } else { "probe_check" };
        writeln!(out, "  br i1 %need, label %accel_init, label %{next}").ok();
        writeln!(out, "accel_init:").ok();
        writeln!(
            out,
            "  %ok = call i32 @briev_accel_init(ptr @briev_accel_descs, i32 {})",
            n_kernels
        )
        .ok();
        writeln!(out, "  store i32 1, ptr @briev_accel_ready").ok();
        writeln!(out, "  br label %{next}").ok();
        // 2026-12-22: registration is process-wide. The first call of
        // each Probe body measures that body's current inputs, even if
        // another (possibly forced) body already initialized the device.
        if !forced {
            writeln!(out, "probe_check:").ok();
            writeln!(out, "  %prior = load i32, ptr @briev_accel_verdict_{name}").ok();
            writeln!(out, "  %pending = icmp eq i32 %prior, -1").ok();
            writeln!(out, "  br i1 %pending, label %probe_run, label %accel_gate").ok();
            writeln!(out, "probe_run:").ok();
            writeln!(out, "  call void @briev_accel_run_probe_{name}(ptr %state)").ok();
            // The copying probe can overwrite a device buffer with its
            // sandbox output. Mixed wrappers download writes on every
            // launch, so the real host state can safely seed the next one.
            writeln!(out, "  call void @briev_accel_invalidate_resident()").ok();
            writeln!(out, "  br label %accel_gate").ok();
        }
        writeln!(out, "accel_gate:").ok();
        // Gpu decision → gate on device availability. Probe → gate on the
        // committed verdict global (set by briev_accel_run_probe_<name>).
        if forced {
            writeln!(out, "  %dev = call i32 @briev_accel_available()").ok();
        } else {
            writeln!(out, "  %dev = load i32, ptr @briev_accel_verdict_{}", name).ok();
        }
        writeln!(out, "  %use = icmp ne i32 %dev, 0").ok();
        writeln!(out, "  br i1 %use, label %accel_gpu, label %accel_cpu").ok();
    }

    /// 2026-08-06 (accel plan): emit `@txn_<name>` as the dispatch wrapper for
    /// an accel body. The reactor calls `@txn_<name>` by name at every
    /// dispatch site (loop_engine counter/ssa paths), so the wrapper — lazy
    /// registry init + device/verdict gate → `briev_accel_launch`, else the CPU
    /// body `@txn_<name>_cpu` — is picked up automatically.
    pub(super) fn emit_accel_dispatch_wrapper(
        &mut self,
        out: &mut String,
        name: &str,
        has_beginprogram: bool,
    ) {
        self.fun.invalidate_state_value_cache();
        let Some(&idx) = self.accel_kernel_idx.get(name) else {
            return;
        };
        // Copy the decision data up front — the emission methods below borrow
        // `self` mutably (gen_reg, emit_state_gep, emit_work_item_count).
        let forced = self.accel_entries[name].forced;
        let n_kernels = self.accel_kernel_idx.len();
        // 2026-09-07: reset cur_block for the fresh function.
        self.fun.cur_block = None;
        writeln!(
            out,
            "define void @txn_{}({}) local_unnamed_addr {{",
            name, self.ctx.state_ptr_param
        )
        .ok();
        writeln!(out, "entry:").ok();
        Self::emit_accel_first_use(out, name, forced, n_kernels);
        writeln!(out, "accel_gpu:").ok();
        crate::proof_census::record_obligation(
            crate::proof_census::SiteKind::AccelGate,
            "accel.verdict_gate",
            name,
            "",
        );
        let work = self.emit_work_item_count(out, name);
        // 2026-09-02 (--accel-cpu-fallback N, plan 2026-09-02-gpu-portfolio-and-fallback):
        // shapes below the work-item threshold fall to the CPU loop. The
        // NVIDIA 576.99 driver nondeterministically loses stores on small
        // dispatches (BUGS.md) and a tiny grid cannot amortize the launch.
        // Const-bound shapes fold the gate at compile time; runtime-bound
        // shapes icmp+branch. Only the .bv mixed lane carries this — .abv
        // stays GPU-only by charter.
        let folded_to_cpu = matches!(
            self.ctx.accel_cpu_fallback,
            Some(threshold)
                if work.parse::<u64>().map(|lit| lit < threshold).unwrap_or(false)
        );
        if folded_to_cpu {
            writeln!(out, "  br label %accel_cpu").ok();
        } else {
            if let Some(threshold) = self.ctx.accel_cpu_fallback {
                if work.parse::<u64>().is_err() {
                    // Runtime-bound shape: gate at run time.
                    writeln!(out, "  %wg_ok = icmp uge i64 {}, {}", work, threshold).ok();
                    writeln!(
                        out,
                        "  br i1 %wg_ok, label %accel_dispatch, label %accel_cpu"
                    )
                    .ok();
                    writeln!(out, "accel_dispatch:").ok();
                }
            }
            // 2026-09-01 (Track B): kernel-pinned programs use the RESIDENT path
            // (push dirty scalars, dispatch, pull written fields back) instead of
            // the full-copy launch (pack ALL fields, push, pull, unpack ALL).
            // 2026-11-06 (§12 W3): the Sum idiom lane dispatches rows*32
            // invocations (one 32-lane subgroup per row, LocalSize 32) — the
            // launch work is the row count times the subgroup width; the
            // counter fast-forward below still stores the ROW count. The
            // resident path is skipped: its flat fallback would under-dispatch
            // a row-form kernel 32×.
            // PE-0: the work-item-map shape is consumed by the GPU dispatch.
            crate::proof_census::record_consumed(
                crate::proof_census::SiteKind::LoopStructure,
                "accel.work_item_map.gpu_dispatch",
                name,
                "work_item_map",
                "accel.work_item_map",
                "accel_gpu_dispatch",
            );
            let idiom_lane = self.accel_entries[name].shape.idiom_lane;
            if idiom_lane {
                writeln!(out, "  %wn = mul i64 {}, 32", work).ok();
            }
            if self.ctx.accel_resident_ok && !idiom_lane {
                writeln!(
                    out,
                    "  %r = call i32 @briev_accel_launch_resident(i32 {}, ptr %state, i64 {})",
                    idx, work
                )
                .ok();
                writeln!(
                    out,
                    "  %dl = call i32 @briev_accel_download_written(i32 {}, ptr %state)",
                    idx
                )
                .ok();
            } else if idiom_lane {
                writeln!(
                    out,
                    "  %r = call i32 @briev_accel_launch(i32 {}, ptr %state, i64 %wn)",
                    idx
                )
                .ok();
            } else {
                writeln!(
                    out,
                    "  %r = call i32 @briev_accel_launch(i32 {}, ptr %state, i64 {})",
                    idx, work
                )
                .ok();
            }
            // 2026-08-06 (Design A): the accel node is a NATIVE counted loop over
            // the counter (`[i < N]`, `i = i + 1`). One GPU dispatch covers all N
            // work-items, so fast-forward the counter to N — the loop's `i < N`
            // exit is then satisfied after this single firing, coalescing the
            // N-firing loop into one dispatch without touching loop emission.
            let counter_var = self.accel_entries[name].shape.index_var.clone();
            if let Some(&cfidx) = self.ctx.field_index_map.get(&counter_var) {
                let gp = self.emit_state_gep(out, "  ", "ff", "%state", cfidx);
                let counter_ty = self
                    .ctx
                    .field_types
                    .get(cfidx)
                    .cloned()
                    .unwrap_or_else(|| self.ptr_int_ty());
                let abi_ty = self.accel_work_abi_ty();
                self.emit_loop_counter_store(
                    out,
                    &gp,
                    LoopCounterStore {
                        native_ty: &counter_ty,
                        value: &work,
                        value_ty: abi_ty,
                    },
                );
            }
            writeln!(out, "  ret void").ok();
        } // folded_to_cpu else
        writeln!(out, "accel_cpu:").ok();
        self.emit_accel_cpu_lane(out, name);
        writeln!(out, "}}").ok();
        // Probe-decision bodies (not forced) get the auto-tuning probe
        // functions: CPU lane, GPU lane, output-equality gate, run_probe.
        if !forced {
            self.emit_accel_probe_functions(out, name, has_beginprogram);
        }
    }

    /// Emit the CPU lane. A settled increasing loop descriptor batches the
    /// whole work-item map; every non-proven or non-applicable descriptor
    /// retains the historical single-item call.
    fn emit_accel_cpu_lane(&mut self, out: &mut String, name: &str) {
        // `accel_cpu` has predecessors from both the unavailable-device gate
        // and the threshold gate; no cached load from `accel_gpu` dominates.
        self.fun.invalidate_state_value_cache();
        let accel_counter = self.accel_entries[name].shape.index_var.clone();
        let descriptor = self.loop_descriptors.get(name).cloned();
        let shape = descriptor
            .as_ref()
            .and_then(|descriptor| descriptor.canonical_shape())
            .cloned();
        let fallback = self.accel_cpu_fallback_detail(descriptor.as_ref(), &shape, &accel_counter);
        if fallback.is_none() {
            if let Some(shape) = shape.as_ref() {
                if let Some(cfidx) = self.ctx.field_index_map.get(&shape.counter).copied() {
                    if let Some(bound) = self.emit_loop_shape_bound(out, shape) {
                        self.record_accel_cpu_consumed(name, descriptor.as_ref());
                        self.emit_accel_cpu_counted_loop(out, name, cfidx, &bound);
                        Self::emit_accel_cpu_invalidate(out, name);
                        return;
                    }
                }
            }
        }
        let detail = fallback.unwrap_or_else(|| "unresolved-loop-bound".to_string());
        self.emit_accel_cpu_single_item(out, name, &detail);
    }

    fn accel_cpu_fallback_detail(
        &self,
        descriptor: Option<&crate::hir::LoopDescriptor>,
        shape: &Option<crate::analysis::loop_shape::LoopShape>,
        accel_counter: &str,
    ) -> Option<String> {
        if let Some(reason) = descriptor.and_then(crate::hir::LoopDescriptor::fallback_reason) {
            return Some(reason);
        }
        let Some(shape) = shape else {
            return Some("no-canonical-loop-shape".to_string());
        };
        if shape.direction != crate::analysis::transition_graph::ConvergeDirection::Increasing {
            return Some("loop-direction-not-increasing".to_string());
        }
        if shape.counter != accel_counter {
            return Some("accel-counter-descriptor-mismatch".to_string());
        }
        None
    }

    fn record_accel_cpu_consumed(
        &self,
        name: &str,
        descriptor: Option<&crate::hir::LoopDescriptor>,
    ) {
        let Some(token) = descriptor.and_then(crate::hir::LoopDescriptor::fact_token) else {
            return;
        };
        crate::proof_census::record_consumed(
            crate::proof_census::SiteKind::LoopStructure,
            "accel.work_item_map.cpu_counted_loop",
            name,
            "work_item_map",
            &token,
            "llvm.accel_cpu_counted_batch",
        );
    }

    /// Resolve the canonical loop bound into a value plus its emission facts.
    /// The descriptor shape is parity-gated against the typed fact before
    /// callers reach this helper. A literal carries no type — the comparison
    /// word supplies it. Field/init bounds carry their native LLVM width and
    /// signedness so the caller can pick a common word without truncation.
    fn emit_loop_shape_bound(
        &mut self,
        out: &mut String,
        shape: &crate::analysis::loop_shape::LoopShape,
    ) -> Option<LoopBoundValue> {
        use crate::analysis::loop_shape::Bound;
        match &shape.bound {
            Bound::Literal(n) => Some(LoopBoundValue {
                value: n.to_string(),
                llvm_ty: None,
                unsigned: false,
            }),
            Bound::Field(name) => {
                let idx = *self.ctx.field_index_map.get(name)?;
                Some(self.emit_loop_bound_field(out, idx))
            }
            Bound::Const(name) | Bound::Init(name) => self.emit_named_loop_bound(out, name),
            Bound::Unknown(_) => None,
        }
    }

    fn emit_named_loop_bound(&mut self, out: &mut String, name: &str) -> Option<LoopBoundValue> {
        if let Some((_, Expr::Decimal(n))) = self.ctx.constants.get(name) {
            return Some(LoopBoundValue {
                value: n.to_string(),
                llvm_ty: None,
                unsigned: false,
            });
        }
        if let Some(&idx) = self.ctx.field_index_map.get(name) {
            return Some(self.emit_loop_bound_field(out, idx));
        }
        if let Some(init) = self.ctx.inits.get(name).cloned() {
            let llvm_ty = protocol_llvm_type(&init.ty, self.ctx.type_universe.as_ref());
            if super::int_width(&llvm_ty).is_none() {
                return None;
            }
            let reg = self.fun.next_reg_with_prefix("acb");
            writeln!(out, "  {} = load {}, ptr @{}, align 8", reg, llvm_ty, name).ok();
            self.fun.record_value_width(reg.clone(), llvm_ty.clone());
            return Some(LoopBoundValue {
                value: reg,
                llvm_ty: Some(llvm_ty),
                unsigned: self.is_protocol_member(&init.ty, "UInt"),
            });
        }
        None
    }

    fn emit_loop_bound_field(&mut self, out: &mut String, idx: usize) -> LoopBoundValue {
        let (raw, briev_ty) = self.emit_state_load_i64_by_idx(out, "  ", idx);
        let native_ty = self
            .ctx
            .field_types
            .get(idx)
            .cloned()
            .unwrap_or_else(|| self.ptr_int_ty());
        LoopBoundValue {
            value: raw,
            llvm_ty: Some(native_ty),
            unsigned: self.is_protocol_member(&briev_ty, "UInt"),
        }
    }

    /// Choose a common comparison word for a loop counter and bound: the
    /// widest of the target Int word and every typed operand, so a 32-bit
    /// target never truncates an i64 field and x86-64 keeps its i64 compare.
    fn loop_word_ty(&self, operand_tys: &[&str], extra: Option<&str>) -> String {
        let mut bits = self.ctx.int_bits.max(1);
        for ty in operand_tys.iter().copied().chain(extra) {
            if let Some(width) = super::int_width(ty) {
                bits = bits.max(width as u64);
            }
        }
        format!("i{}", bits)
    }

    /// Widen `raw` from its native integer width to the common comparison
    /// word. Callers pick a word at least as wide as every operand, so this
    /// is always an extension, never a truncation.
    fn widen_loop_value(
        &mut self,
        out: &mut String,
        raw: &str,
        from: &LoopInt<'_>,
        target_ty: &str,
    ) -> String {
        if from.ty == target_ty {
            return raw.to_string();
        }
        let wide = self.fun.next_reg_with_prefix("acv");
        let op = if from.unsigned { "zext" } else { "sext" };
        writeln!(
            out,
            "  {} = {} {} {} to {}",
            wide, op, from.ty, raw, target_ty
        )
        .ok();
        wide
    }

    fn emit_loop_counter_store(
        &mut self,
        out: &mut String,
        ptr: &str,
        store: LoopCounterStore<'_>,
    ) {
        let align = self.align_of(store.native_ty);
        if store.native_ty == store.value_ty {
            writeln!(
                out,
                "  store {} {}, ptr {}, align {}",
                store.native_ty, store.value, ptr, align
            )
            .ok();
            return;
        }
        let narrowed = self.fun.next_reg_with_prefix("acs");
        writeln!(
            out,
            "  {} = trunc {} {} to {}",
            narrowed, store.value_ty, store.value, store.native_ty
        )
        .ok();
        writeln!(
            out,
            "  store {} {}, ptr {}, align {}",
            store.native_ty, narrowed, ptr, align
        )
        .ok();
    }

    /// Fixed-width C ABI word for the accel runtime's work-item count. This
    /// is deliberately not the target word: briev_accel_launch takes a C
    /// `long long` on every triple.
    fn accel_work_abi_ty(&self) -> &'static str {
        "i64" // briev_accel_launch C ABI: work-item count is a 64-bit integer
    }

    /// Convert a typed bound to the accel runtime's fixed ABI word. Literals
    /// remain contextual so the consuming call supplies the ABI type.
    fn loop_value_to_work_abi(&mut self, out: &mut String, value: LoopBoundValue) -> String {
        let Some(ty) = value.llvm_ty else {
            return value.value;
        };
        let abi_ty = self.accel_work_abi_ty();
        if ty == abi_ty {
            return value.value;
        }
        let wide = self.fun.next_reg_with_prefix("acw");
        let op = if value.unsigned { "zext" } else { "sext" };
        writeln!(
            out,
            "  {} = {} {} {} to {}",
            wide, op, ty, value.value, abi_ty
        )
        .ok();
        wide
    }

    /// The batch calls the exact single-item body in increasing work-item
    /// order and never adds a fast-math or reassociation flag, so FP order is
    /// whatever the source body's numeric licence already permits.
    fn emit_accel_cpu_counted_loop(
        &mut self,
        out: &mut String,
        name: &str,
        cfidx: usize,
        bound: &LoopBoundValue,
    ) {
        let native_ty = self
            .ctx
            .field_types
            .get(cfidx)
            .cloned()
            .unwrap_or_else(|| self.ptr_int_ty());
        let briev_ty = self
            .ctx
            .field_briev_types
            .get(cfidx)
            .cloned()
            .unwrap_or_else(Type::int);
        let unsigned = self.is_protocol_member(&briev_ty, "UInt");
        let word_ty = self.loop_word_ty(&[native_ty.as_str()], bound.llvm_ty.as_deref());
        let bound_value = self.widen_loop_bound(out, bound, &word_ty);
        let cptr = self.emit_state_gep(out, "  ", "acp", "%state", cfidx);
        writeln!(
            out,
            "  store {} 0, ptr {}, align {}",
            native_ty,
            cptr,
            self.align_of(&native_ty)
        )
        .ok();
        writeln!(out, "  br label %accel_cpu.cond").ok();
        let ctx = AccelCpuLoopCtx {
            name,
            cfidx,
            native_ty: &native_ty,
            unsigned,
            word_ty: &word_ty,
            bound: &bound_value,
            cptr: &cptr,
        };
        let current = self.emit_accel_cpu_loop_cond(out, &ctx);
        self.emit_accel_cpu_loop_body(out, &ctx, &current);
        self.emit_accel_cpu_loop_done(out, &ctx);
    }

    fn widen_loop_bound(
        &mut self,
        out: &mut String,
        bound: &LoopBoundValue,
        word_ty: &str,
    ) -> String {
        let Some(bound_ty) = bound.llvm_ty.as_deref() else {
            return bound.value.clone();
        };
        if bound_ty == word_ty {
            return bound.value.clone();
        }
        let from = LoopInt {
            ty: bound_ty,
            unsigned: bound.unsigned,
        };
        self.widen_loop_value(out, &bound.value, &from, word_ty)
    }

    fn emit_accel_cpu_loop_cond(&mut self, out: &mut String, ctx: &AccelCpuLoopCtx<'_>) -> String {
        writeln!(out, "accel_cpu.cond:").ok();
        self.fun.invalidate_state_value_cache();
        let (raw, _) = self.emit_state_load_i64_by_idx(out, "  ", ctx.cfidx);
        let current = self.widen_loop_value(
            out,
            &raw,
            &LoopInt {
                ty: ctx.native_ty,
                unsigned: ctx.unsigned,
            },
            ctx.word_ty,
        );
        let cmp = self.fun.next_reg_with_prefix("acc");
        let op = if ctx.unsigned { "ult" } else { "slt" };
        writeln!(
            out,
            "  {} = icmp {} {} {}, {}",
            cmp, op, ctx.word_ty, current, ctx.bound
        )
        .ok();
        writeln!(
            out,
            "  br i1 {}, label %accel_cpu.body, label %accel_cpu.done",
            cmp
        )
        .ok();
        current
    }

    fn emit_accel_cpu_loop_body(
        &mut self,
        out: &mut String,
        ctx: &AccelCpuLoopCtx<'_>,
        current: &str,
    ) {
        writeln!(out, "accel_cpu.body:").ok();
        writeln!(out, "  call void @txn_{}_cpu(ptr %state)", ctx.name).ok();
        self.fun.invalidate_state_value_cache();
        let (raw, _) = self.emit_state_load_i64_by_idx(out, "  ", ctx.cfidx);
        let next = self.widen_loop_value(
            out,
            &raw,
            &LoopInt {
                ty: ctx.native_ty,
                unsigned: ctx.unsigned,
            },
            ctx.word_ty,
        );
        let progress = self.fun.next_reg_with_prefix("acg");
        let op = if ctx.unsigned { "ugt" } else { "sgt" };
        writeln!(
            out,
            "  {} = icmp {} {} {}, {}",
            progress, op, ctx.word_ty, next, current
        )
        .ok();
        writeln!(
            out,
            "  br i1 {}, label %accel_cpu.cond, label %accel_cpu.done",
            progress
        )
        .ok();
    }

    fn emit_accel_cpu_loop_done(&mut self, out: &mut String, ctx: &AccelCpuLoopCtx<'_>) {
        writeln!(out, "accel_cpu.done:").ok();
        self.fun.invalidate_state_value_cache();
        let (raw, _) = self.emit_state_load_i64_by_idx(out, "  ", ctx.cfidx);
        let final_counter = self.widen_loop_value(
            out,
            &raw,
            &LoopInt {
                ty: ctx.native_ty,
                unsigned: ctx.unsigned,
            },
            ctx.word_ty,
        );
        let reached = self.fun.next_reg_with_prefix("acr");
        let op = if ctx.unsigned { "uge" } else { "sge" };
        writeln!(
            out,
            "  {} = icmp {} {} {}, {}",
            reached, op, ctx.word_ty, final_counter, ctx.bound
        )
        .ok();
        writeln!(
            out,
            "  br i1 {}, label %accel_cpu.complete, label %accel_cpu.after",
            reached
        )
        .ok();
        writeln!(out, "accel_cpu.complete:").ok();
        self.emit_loop_counter_store(
            out,
            ctx.cptr,
            LoopCounterStore {
                native_ty: ctx.native_ty,
                value: ctx.bound,
                value_ty: ctx.word_ty,
            },
        );
        writeln!(out, "  br label %accel_cpu.after").ok();
        writeln!(out, "accel_cpu.after:").ok();
    }

    fn emit_accel_cpu_single_item(&mut self, out: &mut String, name: &str, reason: &str) {
        crate::proof_census::record_missing_fact(
            crate::proof_census::SiteKind::LoopStructure,
            "accel.work_item_map.cpu_counted_loop",
            name,
            "work_item_map",
            reason,
        );
        writeln!(out, "  call void @txn_{}_cpu(ptr %state)", name).ok();
        Self::emit_accel_cpu_invalidate(out, name);
    }

    fn emit_accel_cpu_invalidate(out: &mut String, name: &str) {
        crate::proof_census::record_obligation(
            crate::proof_census::SiteKind::AccelInvalidate,
            "accel.invalidate_resident",
            name,
            "cpu_path",
        );
        // Track B coherence: the CPU body wrote HOST state — the VRAM
        // working set is stale. Clear the seed so the next resident launch
        // re-pushes ALL fields from the host.
        writeln!(out, "  call void @briev_accel_invalidate_resident()").ok();
        writeln!(out, "  ret void").ok();
    }

    /// The kernel's work-item count (the `[i < N]` bound) as an i64 register
    /// or constant. State scalars are loaded; literals inline; CONST bounds
    /// (2026-08-31, plan abv-gpu-by-default: `[i < N2]` with `const N2`) are
    /// inlined from the module's constant table; anything else resolves to 0
    /// (the kernel dispatch then no-ops — callers should verify the bound
    /// shape at analysis time).
    fn emit_work_item_count(&mut self, out: &mut String, name: &str) -> String {
        self.fun.invalidate_state_value_cache();
        let value = self.emit_work_item_count_value(out, name);
        self.loop_value_to_work_abi(out, value)
    }

    fn emit_work_item_count_value(&mut self, out: &mut String, name: &str) -> LoopBoundValue {
        let zero = || LoopBoundValue {
            value: "0".to_string(),
            llvm_ty: None,
            unsigned: false,
        };
        let count_expr = self
            .accel_entries
            .get(name)
            .and_then(|entry| entry.shape.count_expr.clone());
        match count_expr {
            Some(Expr::Decimal(n)) => LoopBoundValue {
                value: n.to_string(),
                llvm_ty: None,
                unsigned: false,
            },
            // A state field, a compile-time constant, or an init global all
            // share one typed resolver; the dispatch reads it in typed form
            // and converts only where the C ABI requires the fixed word.
            Some(Expr::Identifier(f)) => self.emit_named_loop_bound(out, &f).unwrap_or_else(zero),
            // 2026-08-31: a literal-valued const EXPRESSION (`const N:
            // Int = 64 * 64;` folded by the typechecker to a Decimal)
            // arrives here pre-folded; anything else is 0.
            _ => zero(),
        }
    }

    /// Emit the auto-tuning probe functions for one Probe-decision accel body
    /// (Design A): CPU lane (run the counted loop to completion), GPU lane (one
    /// dispatch + counter fast-forward), output-equality gate (write buffers
    /// within tolerance), and the run_probe that times both lanes and commits
    /// the verdict global. The runtime (`briev_accel_probe`) manages the two
    /// lane state copies. `has_beginprogram` is true when the body's
    /// precondition reads `beginprogram` — those bodies carry the entry-flag
    /// goal check, which run_probe must therefore sandbox (save/restore).
    pub(super) fn emit_accel_probe_functions(
        &mut self,
        out: &mut String,
        name: &str,
        has_beginprogram: bool,
    ) {
        self.fun.invalidate_state_value_cache();
        let Some(&idx) = self.accel_kernel_idx.get(name) else {
            return;
        };
        let entry = &self.accel_entries[name];
        let counter = entry.shape.index_var.clone();
        let Some(&cfidx) = self.ctx.field_index_map.get(&counter) else {
            return;
        };
        let state_size = self.ctx.state_size_bytes;

        // ── CPU lane: reset the counter to 0, then run the counted loop to
        //    completion (each @txn_<name>_cpu firing advances `i`).
        self.fun.invalidate_state_value_cache();
        let counter_ty = self
            .ctx
            .field_types
            .get(cfidx)
            .cloned()
            .unwrap_or_else(|| self.ptr_int_ty());
        let counter_briev = self
            .ctx
            .field_briev_types
            .get(cfidx)
            .cloned()
            .unwrap_or_else(Type::int);
        let counter_unsigned = self.is_protocol_member(&counter_briev, "UInt");
        let cmp_op = if counter_unsigned { "ult" } else { "slt" };
        writeln!(
            out,
            "define void @briev_accel_probe_cpu_{}(ptr %state) {{",
            name
        )
        .ok();
        writeln!(out, "entry:").ok();
        let cg = self.emit_state_gep(out, "  ", "pc", "%state", cfidx);
        writeln!(
            out,
            "  store {} 0, ptr {}, align {}",
            counter_ty,
            cg,
            self.align_of(&counter_ty)
        )
        .ok();
        writeln!(out, "  br label %pc.cond").ok();
        writeln!(out, "pc.cond:").ok();
        let abi_ty = self.accel_work_abi_ty();
        let (raw_ic, _) = self.emit_state_load_i64_by_idx(out, "  ", cfidx);
        let ic = self.widen_loop_value(
            out,
            &raw_ic,
            &LoopInt {
                ty: &counter_ty,
                unsigned: counter_unsigned,
            },
            abi_ty,
        );
        let n = self.emit_work_item_count(out, name);
        let cmp = self.fun.next_reg_with_prefix("pcc");
        writeln!(out, "  {} = icmp {} {} {}, {}", cmp, cmp_op, abi_ty, ic, n).ok();
        writeln!(out, "  br i1 {}, label %pc.body, label %pc.done", cmp).ok();
        writeln!(out, "pc.body:").ok();
        writeln!(out, "  call void @txn_{}_cpu(ptr %state)", name).ok();
        writeln!(out, "  br label %pc.cond").ok();
        writeln!(out, "pc.done:").ok();
        writeln!(out, "  ret void").ok();
        writeln!(out, "}}").ok();

        // ── GPU lane: reset the counter, one dispatch of N work-items, then
        //    fast-forward the counter so the state matches the CPU lane's.
        self.fun.invalidate_state_value_cache();
        writeln!(
            out,
            "define void @briev_accel_probe_gpu_{}(ptr %state) {{",
            name
        )
        .ok();
        writeln!(out, "entry:").ok();
        let cg2 = self.emit_state_gep(out, "  ", "pg", "%state", cfidx);
        writeln!(
            out,
            "  store {} 0, ptr {}, align {}",
            counter_ty,
            cg2,
            self.align_of(&counter_ty)
        )
        .ok();
        let ng = self.emit_work_item_count(out, name);
        writeln!(
            out,
            "  %r = call i32 @briev_accel_launch(i32 {}, ptr %state, i64 {})",
            idx, ng
        )
        .ok();
        let abi_ty = self.accel_work_abi_ty();
        self.emit_loop_counter_store(
            out,
            &cg2,
            LoopCounterStore {
                native_ty: &counter_ty,
                value: &ng,
                value_ty: abi_ty,
            },
        );
        writeln!(out, "  ret void").ok();
        writeln!(out, "}}").ok();

        // ── Output-equality gate: compare every write buffer element-wise
        //    within tolerance (Float) / exactly (Int). The gate doubles as the
        //    safety net against GPU codegen bugs (D7).
        self.fun.invalidate_state_value_cache();
        writeln!(
            out,
            "define i8 @briev_accel_gpu_ok_{}(ptr %a, ptr %b, double %tol) {{",
            name
        )
        .ok();
        writeln!(out, "entry:").ok();
        self.emit_probe_ok_body(out, name, cfidx);
        writeln!(out, "fail:").ok();
        writeln!(out, "  ret i8 0").ok();
        writeln!(out, "}}").ok();

        // ── run_probe: time both lanes on separate state copies via the
        //    runtime, commit the verdict global. Tunables from
        //    config/ir-lowering.dbvl (config_tuning::ir_lowering).
        let tuning = crate::config_tuning::ir_lowering();
        self.fun.invalidate_state_value_cache();
        writeln!(
            out,
            "define void @briev_accel_run_probe_{}(ptr %state) {{",
            name
        )
        .ok();
        writeln!(out, "entry:").ok();
        // 2026-09-25 (probe sandbox purity): the CPU lane runs
        // @txn_<name>_cpu, whose beginprogram goal check clears the REAL
        // @briev_begin_<name> global when the goal is met ON THE COPY
        // (2026-09-25 bug 11: nbody_newton_accel hung — the probe cleared the
        // entry flag, so the real reactor's init node never fired again).
        // The probe is a what-if measurement: snapshot the flag before the
        // lanes run and restore it after the verdict is committed, so the
        // sandbox leaves no global trace. Only beginprogram bodies carry the
        // goal check; other bodies never touch the flag.
        if has_beginprogram {
            writeln!(out, "  %begin.save = load i1, ptr @briev_begin_{}", name).ok();
        }
        writeln!(out, "  %v = call i32 @briev_accel_probe(").ok();
        writeln!(
            out,
            "    ptr @briev_accel_probe_cpu_{}, ptr @briev_accel_probe_gpu_{},",
            name, name
        )
        .ok();
        //    {:?} (not {:e}): LLVM IR float literals must carry a decimal
        //    point — `1e-4` parses as an integer token and fails clang/opt
        //    ("integer constant must have integer type"); Rust's Debug
        //    format prints 1e-4 as "0.0001" (round-trip shortest, always
        //    with '.').
        writeln!(
            out,
            "    ptr %state, i64 {}, i64 {}, double {:?}, double {:?},",
            state_size,
            tuning.accel_probe_k,
            tuning.accel_probe_tolerance,
            tuning.accel_probe_margin
        )
        .ok();
        writeln!(out, "    ptr @briev_accel_gpu_ok_{})", name).ok();
        writeln!(out, "  store i32 %v, ptr @briev_accel_verdict_{}", name).ok();
        if has_beginprogram {
            writeln!(out, "  store i1 %begin.save, ptr @briev_begin_{}", name).ok();
        }
        writeln!(out, "  ret void").ok();
        writeln!(out, "}}").ok();
    }

    /// Emit the write-buffer comparison body of the output-equality gate.
    ///
    /// 2026-11-09 (plan intel-lane-ceilings-and-probe-cost): arrays are
    /// compared in a RUNTIME LOOP, one loop per write buffer. The old emission
    /// unrolled one basic block per element — a 1M-element buffer produced
    /// ~640 MB of IR and >45 min of link time (const-bound Intel gates). The
    /// comparison is still element-for-element; only the emission is compact.
    fn emit_probe_ok_body(&mut self, out: &mut String, name: &str, counter_fidx: usize) {
        let entry = &self.accel_entries[name];
        let groups = Self::probe_ok_groups(
            &entry.shape,
            &self.ctx.field_index_map,
            &self.ctx.field_types,
            counter_fidx,
        );
        // Entry falls into the first group (or straight to ok.final).
        let first = if groups.is_empty() {
            "ok.final".to_string()
        } else {
            "ok.0".to_string()
        };
        writeln!(out, "  br label %{}", first).ok();
        for (gi, group) in groups.iter().enumerate() {
            let next = if gi + 1 < groups.len() {
                format!("ok.{}", gi + 1)
            } else {
                "ok.final".to_string()
            };
            match group {
                ProbeGroup::Scalar { fidx, elem } => {
                    writeln!(out, "ok.{}:", gi).ok();
                    let xa = self.fun.gen_reg();
                    let ya = self.fun.gen_reg();
                    let x = self.fun.gen_reg();
                    let y = self.fun.gen_reg();
                    writeln!(
                        out,
                        "  {} = getelementptr inbounds %State, ptr %a, i32 0, i32 {}",
                        xa, fidx
                    )
                    .ok();
                    writeln!(
                        out,
                        "  {} = getelementptr inbounds %State, ptr %b, i32 0, i32 {}",
                        ya, fidx
                    )
                    .ok();
                    writeln!(out, "  {} = load {}, ptr {}", x, elem, xa).ok();
                    writeln!(out, "  {} = load {}, ptr {}", y, elem, ya).ok();
                    self.emit_probe_cmp(
                        out,
                        ProbeCmpArg {
                            elem,
                            x: &x,
                            y: &y,
                            next: &next,
                        },
                    );
                }
                ProbeGroup::Array { fidx, count, elem } => {
                    self.emit_probe_array_loop(
                        out,
                        ProbeArrayLoop {
                            gi,
                            fidx: *fidx,
                            count: *count,
                            elem,
                            next: &next,
                        },
                    );
                }
            }
        }
        writeln!(out, "ok.final:").ok();
        writeln!(out, "  ret i8 1").ok();
    }

    /// One write buffer's element loop: `for k in 0..count: compare a[k], b[k]`.
    /// The first mismatch branches to `fail`; exhaustion falls into `next`.
    fn emit_probe_array_loop(&mut self, out: &mut String, g: ProbeArrayLoop<'_>) {
        let ProbeArrayLoop {
            gi,
            fidx,
            count,
            elem,
            next,
        } = g;
        let header = format!("ok.{}.head", gi);
        let body = format!("ok.{}.body", gi);
        let cont = format!("ok.{}.cont", gi);
        let k = self.fun.gen_reg();
        let k_next = self.fun.gen_reg();
        let done = self.fun.gen_reg();
        writeln!(out, "ok.{}:", gi).ok();
        writeln!(out, "  br label %{}", header).ok();
        writeln!(out, "{}:", header).ok();
        // count == 0 keeps the historical "compare element 0" semantic.
        let bound = count.max(1);
        writeln!(
            out,
            "  {} = phi i64 [ 0, %ok.{} ], [ {}, %{} ]",
            k, gi, k_next, cont
        )
        .ok();
        writeln!(out, "  {} = icmp uge i64 {}, {}", done, k, bound).ok();
        writeln!(out, "  br i1 {}, label %{}, label %{}", done, next, body).ok();
        writeln!(out, "{}:", body).ok();
        let xa = self.fun.gen_reg();
        let ya = self.fun.gen_reg();
        let x = self.fun.gen_reg();
        let y = self.fun.gen_reg();
        writeln!(
            out,
            "  {} = getelementptr inbounds %State, ptr %a, i32 0, i32 {}, i64 {}",
            xa, fidx, k
        )
        .ok();
        writeln!(
            out,
            "  {} = getelementptr inbounds %State, ptr %b, i32 0, i32 {}, i64 {}",
            ya, fidx, k
        )
        .ok();
        writeln!(out, "  {} = load {}, ptr {}", x, elem, xa).ok();
        writeln!(out, "  {} = load {}, ptr {}", y, elem, ya).ok();
        self.emit_probe_cmp(
            out,
            ProbeCmpArg {
                elem,
                x: &x,
                y: &y,
                next: &cont,
            },
        );
        writeln!(out, "{}:", cont).ok();
        writeln!(out, "  {} = add i64 {}, 1", k_next, k).ok();
        writeln!(out, "  br label %{}", header).ok();
    }

    /// The output-equality gate's groups, one per write buffer (2026-11-09:
    /// constant IR — never one check per element).
    fn probe_ok_groups(
        shape: &crate::analysis::accel::KernelShape,
        field_index_map: &std::collections::HashMap<String, usize>,
        field_types: &[String],
        counter_fidx: usize,
    ) -> Vec<ProbeGroup> {
        shape
            .write_buffers
            .iter()
            .filter_map(|buf| field_index_map.get(buf).copied())
            .filter(|&fidx| fidx != counter_fidx)
            .map(|fidx| {
                let ty = &field_types[fidx];
                if let Some(rest) = ty.strip_prefix('[') {
                    let mut parts = rest.split(" x ");
                    let count: u64 = parts
                        .next()
                        .and_then(|n| n.trim().parse().ok())
                        .unwrap_or(0);
                    let elem = parts
                        .next()
                        .unwrap_or("i64")
                        .trim_end_matches(']')
                        .trim()
                        .to_string();
                    ProbeGroup::Array { fidx, count, elem }
                } else {
                    ProbeGroup::Scalar {
                        fidx,
                        elem: ty.clone(),
                    }
                }
            })
            .collect()
    }

    /// Emit `if !(x within tol of y) br fail, else br <next>` — Float within
    /// tolerance, Int exact equality.
    fn emit_probe_cmp(&mut self, out: &mut String, a: ProbeCmpArg<'_>) {
        let elem = a.elem;
        let x = a.x;
        let y = a.y;
        let next = a.next;
        let is_float = elem == "float" || elem == "double";
        let cmp = self.fun.gen_reg();
        if is_float {
            let tol = self.fun.gen_reg();
            let lo = self.fun.gen_reg();
            let hi = self.fun.gen_reg();
            let g1 = self.fun.gen_reg();
            let g2 = self.fun.gen_reg();
            let cast = if elem == "float" {
                "fptrunc double %tol to float"
            } else {
                "double %tol"
            };
            writeln!(out, "  {} = {}", tol, cast).ok();
            writeln!(out, "  {} = fsub {} {}, {}", lo, elem, y, tol).ok();
            writeln!(out, "  {} = fadd {} {}, {}", hi, elem, y, tol).ok();
            writeln!(out, "  {} = fcmp oge {} {}, {}", g1, elem, x, lo).ok();
            writeln!(out, "  {} = fcmp ole {} {}, {}", g2, elem, x, hi).ok();
            writeln!(out, "  {} = and i1 {}, {}", cmp, g1, g2).ok();
        } else {
            writeln!(out, "  {} = icmp eq i64 {}, {}", cmp, x, y).ok();
        }
        let not = self.fun.gen_reg();
        writeln!(out, "  {} = xor i1 {}, true", not, cmp).ok();
        writeln!(out, "  br i1 {}, label %fail, label %{}", not, next).ok();
    }

    /// Emit the beginprogram entry-loop goal check: after a firing, evaluate
    /// the postcondition; when it is met, clear `@briev_begin_<name>` so the
    /// precondition (which reads the flag) stops gating future ticks. This
    /// makes `[beginprogram && <state>]` drive a one-shot entry loop without a
    /// phase gate.
    pub(crate) fn emit_beginprogram_goal_check(
        &mut self,
        out: &mut String,
        txn: &crate::ast::Transaction,
    ) {
        if !Self::expr_has_beginprogram(&txn.contract.pre_condition) {
            return;
        }
        let goal = self.emit_expr(out, &txn.contract.post_condition, "  ");
        let goal_i1 = if goal.ty == Type::bool_() {
            let r = self.fun.gen_reg();
            writeln!(out, "  {} = trunc i8 {} to i1", r, goal.name).ok();
            r
        } else {
            return;
        };
        let label_n = self.fun.txn_counter;
        self.fun.txn_counter += 1;
        let done_lbl = format!("begin.done{}", label_n);
        let cont_lbl = format!("begin.cont{}", label_n);
        writeln!(
            out,
            "  br i1 {}, label %{}, label %{}",
            goal_i1, done_lbl, cont_lbl
        )
        .ok();
        writeln!(out, "{}:", done_lbl).ok();
        writeln!(out, "  store i1 false, ptr @briev_begin_{}", txn.name).ok();
        writeln!(out, "  br label %{}", cont_lbl).ok();
        writeln!(out, "{}:", cont_lbl).ok();
    }

    /// Whether an expression contains the `beginprogram` marker (an entry-loop
    /// precondition conjunct).
    pub(crate) fn expr_has_beginprogram(e: &Expr) -> bool {
        match e {
            Expr::BeginProgram => true,
            Expr::BinaryOp(BinaryOpKind::And, a, b) => {
                Self::expr_has_beginprogram(a) || Self::expr_has_beginprogram(b)
            }
            _ => false,
        }
    }

    pub(super) fn emit_callable_txn(
        &mut self,
        out: &mut String,
        txn: &crate::ast::Transaction,
        name: &str,
        pair_hir: Option<&[crate::hir::stmt::HirStmt]>,
    ) {
        // 2026-11-25 (stage C): same contract as emit_definition — every body
        // starts a fresh epoch.
        self.fun.begin_epoch_public();
        // 2026-11-01: entry allocas and body registers share one namespace.
        // Reset before emitting either; a later reset can reuse entry names.
        // Retire when function construction owns a dedicated register allocator.
        //
        // 2026-11-17 (issue #119): the reset also has to drop the widths recorded
        // for those names — see `reset_register_names`. It is NOT cleared at every
        // counter reset: `emit_inline_member` and the reactive drivers reuse
        // `txn_counter` mid-body, and clearing there dropped widths for registers
        // still in use (it broke `rbv_list_each_wasm`: `%ac0` i64 where wasm32
        // wants i32).
        self.fun.reset_register_names();
        // 2026-07-27: Set txn_name for per-function arena gating.
        self.fun.txn_name = name.to_string();
        // SPEC §2.4: `approx` on the callable licenses its own float ops.
        self.fun
            .set_callable_float_licence(FloatLicence::from_names(
                txn.modifiers.iter().map(|m| m.name.as_str()),
            ));
        self.fun.destination_owner = Some(format!("txn:{name}"));
        self.fun.item_post = Some(txn.contract.post_condition.clone());
        self.fun.pending_cleanup.clear();
        // 2026-12-18 (GAP-09): a callable txn is a new LLVM function. Use the
        // full local reset so `let_binding_allocas`, the just-written caches,
        // tail-loop state, and every other per-function map cannot leak from
        // the previous function's reused `%tN` names.
        self.fun.clear_locals();
        // 2026-12-19 (#324): a callable txn has the same body-derived ABI as a
        // regular defn. A pure txn has no `%state` parameter; a txn reaching
        // machine state (directly, through a callee, or through its contract)
        // keeps it. The fixpoint in export_abi indexes callable txns, so this
        // is the single decision shared with every call site.
        let needs_state = self.ctx.defn_needs_state.get(name).copied().unwrap_or(true);
        self.fun.stateless_body = !needs_state;
        // 2026-07-18: Detect bounded pre-condition (e.g. x < N) — enables
        // Alloca strategy for stack-allocated temporaries within the loop.
        self.fun.is_static_bound = matches!(&txn.contract.pre_condition,
            Expr::BinaryOp(kind, left, _) if matches!(kind,
                crate::ast::BinaryOpKind::Lt | crate::ast::BinaryOpKind::Le
                    | crate::ast::BinaryOpKind::Lt | crate::ast::BinaryOpKind::Ge)
                && matches!(left.as_ref(), Expr::Identifier(_)));
        // 2026-10-16 (S4, fifth path): callable-txn bodies had the SAME flaw-4
        // shape — no reassigned-let pre-declaration, so `let b = 0;` +
        // `when c { b = …; }` demoted the alloca into the guard block while
        // post-guard reads landed outside its dominance. The prologue runs
        // before the parameter slots bind (:pN_s / let_bindings below), so a
        // body let shadows nothing and params win any collision exactly as
        // before. The full `clear_locals()` above has already reset the
        // per-function caches, and this prologue only predeclares the
        // reassigned lets and the entry-block sret result slots.
        // 2026-11-01: Emit this prologue inside entry, below; reassigned lets
        // allocate stack storage and cannot appear between function definitions.
        // Keep it before parameter binding; retire with a unified function builder.

        let has_return = if let Some(ref ot) = txn.output_type {
            match ot {
                crate::ast::OutputType::Single(ty) => !matches!(ty, Type::Void),
                crate::ast::OutputType::Tuple(ts) => !ts.is_empty(),
                _ => false,
            }
        } else {
            !txn.outputs.is_empty() && !matches!(txn.outputs.first(), Some(Type::Void))
        };
        // 2026-07-18: Use correct LLVM type for return instead of always "i64".
        let ret_llvm = if has_return {
            txn.output_type
                .as_ref()
                .and_then(|ot| match ot {
                    crate::ast::OutputType::Single(ty) => Some(self.llvm_ret_abi_type(ty)),
                    _ => None,
                })
                .unwrap_or_else(|| "i64".to_string())
        } else {
            // 2026-09-14 (machine-entry plan): void callable txns define void.
            "void".to_string()
        };

        // Resolve #inline / #?inline directives for callable txns.
        let inline_attr = {
            let dirs = super::directive::resolve_directives(
                &txn.modifiers,
                super::directive::DirectiveCtx::CallableTxn,
            );
            dirs.iter().find_map(|e| {
                if let super::directive::DirectiveEffect::FunctionAttribute(a) = e {
                    Some(format!(" {}", a))
                } else {
                    None
                }
            })
        };
        // 2026-07-19: Auto-inline small callable txns — few params, small body,
        // no frgn calls. Lets LLVM optimize cross-function (e.g. memcmp_loop).
        // 2026-07-31: Phase 2 — the decision is computed once in the frontend
        // (src/analysis/inline_cost.rs, plan §7.3) with a weighted body cost
        // (call=10, binop=1) instead of the `params < 8 && body < 20` statement
        // count. The `term`-statement gate is preserved (has_ffi_or_trigger_stmt
        // treats Term as ffi-like), so callable txns that return via `term` are
        // still never auto-inlined — matching prior behavior.
        let auto_inline = if inline_attr.is_none()
            && self.ctx.inline_decisions.get(name).map_or(false, |d| {
                matches!(
                    *d,
                    crate::analysis::inline_cost::InlineDecision::AlwaysInline
                )
            }) {
            " alwaysinline"
        } else {
            ""
        };
        let inline_str = inline_attr.as_deref().unwrap_or(auto_inline);

        write!(out, "define {} @{}(", ret_llvm, name).ok();
        if needs_state {
            write!(out, "{}", self.ctx.state_ptr_param).ok();
        }
        for (i, (n, t)) in txn.parameters.iter().enumerate() {
            // 2026-07-04: Parameter-level attributes are omitted because
            // Ptr<T> is i64 at the LLVM level (not a pointer type). LLVM
            // function-level attributes (#8) provide the important guarantees
            // (argmemonly, nofree, nosync, nounwind).
            if needs_state || i > 0 {
                let _ = write!(out, ", ");
            }
            let _ = write!(out, "{} %arg{}", self.llvm_type(t), i);
        }
        // A runtime raw access can trap inside a callable transaction too.
        let attributes = if Self::definition_may_trap(&txn.body) {
            "#15"
        } else {
            "#8"
        };
        writeln!(out, ") local_unnamed_addr {attributes}{inline_str} {{").ok();
        writeln!(out, "  entry:").ok();
        self.emit_body_prologue(
            out,
            &txn.body,
            PrologueOpts::default(),
            pair_hir.map(|hir| (hir, txn.parameters.as_slice())),
        );

        // 2026-07-18: Use the function's return type for %result, not always i64.
        // Bool-returning functions need i8 result type to match the define i8 signature.
        // 2026-08-11 (Phase 2a2 fix): a parameterized VOID txn (e.g.
        // `txn set_name(n: String)`) emitted `alloca void` + `store void 0` —
        // invalid LLVM ("void type only allowed for function results") that
        // made llc reject the wasm module. The result slot only exists when
        // the txn actually returns a value.
        if ret_llvm != "void" {
            writeln!(out, "  %result = alloca {}, align 8", ret_llvm).ok();
            // 2026-08-03 (node bridge): a callable txn may return ptr (CStr),
            // float, or double — the zero constant must match the LLVM type or
            // opt rejects it ("integer constant must have integer type" /
            // invalid float literal).
            let init_val = match ret_llvm.as_str() {
                "ptr" => "null".to_string(),
                "float" | "double" => "0.0".to_string(),
                _ => "0".to_string(),
            };
            writeln!(
                out,
                "  store {} {}, ptr %result, align 8",
                ret_llvm, init_val
            )
            .ok();
        }

        for (i, (n, t)) in txn.parameters.iter().enumerate() {
            let raw = format!("%arg{}", i);
            let conv: String;
            // 2026-07-01: Use universe-declared box_op for parameter boxing.
            // Same approach as emit_definition — keeps signature and boxing
            // consistent through universe data.
            let param_llvm_ty = self.llvm_type(t);
            // 2026-07-10: Phase 1 — struct params are passed by pointer (ptr).
            // Convert to i64 via ptrtoint for storage in param_slots.
            if param_llvm_ty == "ptr" {
                let ac = format!("%ac{}", i);
                writeln!(out, "  {} = ptrtoint ptr {} to i64", ac, raw).ok();
                // 2026-11-13 (aggregate-arg ABI): the handle is a real i64 SSA
                // value — record it so outbound call marshalling converts it
                // back to ptr instead of forwarding an i64 as a ptr operand.
                self.fun
                    .record_value_width(ac.clone(), BOXED_WORD.to_string());
                self.fun
                    .record_value_width(ac.clone(), BOXED_WORD.to_string());
                conv = ac;
            } else if param_llvm_ty == "i64" {
                conv = raw;
            } else if self.is_boxed_type(t) {
                // 2026-07-12: box_op removed from ResolvedType — use hardcoded fallback.
                // 2026-07-31: Phase 3 (§8.4-D1) — protocol-membership boxed-type
                // detection + emit_box_value_to_i64 replacing the name match.
                let ac = format!("%ac{}", i);
                self.emit_box_value_to_i64(out, "  ", t, &raw, &ac, &format!("%ai{}", i));
                conv = ac;
            } else if param_llvm_ty.starts_with('i') {
                // 2026-08-11 (Phase 2a2 fix): a narrow integer param — `Int`
                // on wasm32 is i32 (width-aware slots, int_bits=32) but the
                // param slot is always i64. The old `conv = raw` emitted
                // `store i64 %arg0` where %arg0 was i32, which llc rejected
                // ("defined with type 'i32' but expected 'i64'"). Widen to the
                // slot width: signed Int sexts, unsigned UInt zexts.
                let ac = format!("%ac{}", i);
                if self.is_protocol_member(t, "UInt") {
                    writeln!(out, "  {} = zext {} {} to i64", ac, param_llvm_ty, raw).ok();
                } else {
                    writeln!(out, "  {} = sext {} {} to i64", ac, param_llvm_ty, raw).ok();
                }
                conv = ac;
            } else {
                conv = raw;
            }
            let slot = format!("%p{}_s", i);
            writeln!(out, "  {} = alloca i64, align 8", slot).ok();
            writeln!(out, "  store i64 {}, ptr {}, align 8", conv, slot).ok();
            self.fun.param_slots.insert(n.clone(), slot);
        }

        // 2026-10-05 (callable-txn convergence): a `txn` LOOPS until its
        // postcondition holds — the defining feature vs a linear `defn`
        // (BUGS.md "callable txn" 2392/2423, SPEC §1776). The 2026-09-14
        // linear branch keyed on `!txn.is_reactive`, but EVERY parsed txn is
        // non-reactive (`parse_transaction(false, …)`), so it linearized all
        // callable txns — `json_int_digits`/`array_map`-style loops ran once.
        // Its stated target was a `defn` with contract brackets, but defns
        // never reach this path (`emit_definition` has no convergence loop),
        // so the loop here is unconditional.
        writeln!(out, "  br label %loop").ok();
        writeln!(out, "loop:").ok();
        // 2026-07-26: Set convergence target so [expr]; gates inside the txn
        // body branch back to loop: when their condition is false.
        self.fun.convergence_target = Some("loop".to_string());

        for (i, (n, t)) in txn.parameters.iter().enumerate() {
            let slot = format!("%p{}_s", i);
            let loaded = format!("%p{}_l{}", i, self.fun.txn_counter);
            self.fun.txn_counter += 1;
            writeln!(out, "  {} = load i64, ptr {}, align 8", loaded, slot).ok();
            // 2026-07-18: Store the SLOT (alloca) in let_bindings, not the loaded
            // register. This makes assigns to the parameter (`i = i + 1`) store
            // through the alloca correctly. Reads still load from the slot, but
            // LLVM's optimizer merges redundant loads via SROA.
            self.fun.let_bindings.insert(n.clone(), slot.clone());
            // 2026-08-11 (Phase 2a2 fix): boxed params keep their ORIGINAL
            // Briev type — the old `Type::int()` downgrade made a boxed String
            // param look like an Int, and on wasm32 (int_bits=32) `int()` maps
            // to i32, so `name = n` emitted `sext i32` on a value that is
            // genuinely i64 (the boxed address). The identifier load now unboxes
            // the i64 slot into the native representation (inttoptr for
            // String/Data, trunc for Char/Bool) — same as state-field reads.
            self.fun.let_binding_types.insert(n.clone(), t.clone());
            self.fun.let_original_types.insert(n.clone(), t.clone());
        }

        // 2026-07-20: Set fn_ret_ty so term codegen stores with the correct type
        // (Bool → i8, Int → i64, etc.) instead of whatever the previous function left.
        self.fun.fn_ret_ty = ret_llvm.clone();
        self.fun.callable_txn_result = Some("%result".to_string());
        self.fun.callable_txn_post_label = Some("post".to_string());
        self.fun.in_callable_txn = true;
        self.fun.terminated = false;
        self.fun.returns_i64 = has_return;

        if !matches!(txn.contract.pre_condition, Expr::Bool(true)) {
            let cond = self.emit_expr(out, &txn.contract.pre_condition, "  ");
            let i1 = format!("%pc{}", self.fun.txn_counter);
            self.fun.txn_counter += 1;
            if cond.ty == Type::bool_() {
                writeln!(out, "  {} = trunc i8 {} to i1", i1, cond).ok();
            } else {
                writeln!(out, "  {} = icmp ne i64 {}, 0", i1, cond).ok();
            }
            writeln!(out, "  br i1 {}, label %body, label %done", i1).ok();
        } else {
            writeln!(out, "  br label %body").ok();
        }

        writeln!(out, "body:").ok();

        // 2026-11-12 (H5 phase C): the body loop walks the pair — pure
        // inserts flush natively before each source slot; the paired HIR
        // statement emits natively with the SOURCE statement as splice.
        // Without a valid pair this is the plain AST walk.
        let mut hi = 0usize;
        for s in &txn.body {
            if self.fun.terminated {
                break;
            }
            if let Some(pair) = pair_hir {
                if let Some(reg) =
                    super::emit_hir_stmt::emit_pending_inserts(self, out, pair, &mut hi, "  ")
                {
                    self.fun.last_expr_reg = Some(reg.name);
                    self.fun.last_expr_ty = Some(reg.ty.clone());
                    continue;
                }
            }
            let hir_stmt = pair_hir.and_then(|p| p.get(hi));
            if let Some(reg) =
                super::emit_hir_stmt::emit_body_statement(self, out, hir_stmt, s, "  ")
            {
                self.fun.last_expr_reg = Some(reg.name);
                self.fun.last_expr_ty = Some(reg.ty.clone());
            }
            hi += usize::from(hir_stmt.is_some());
        }
        if let Some(pair) = pair_hir {
            while !self.fun.terminated {
                match super::emit_hir_stmt::emit_pending_inserts(self, out, pair, &mut hi, "  ") {
                    Some(reg) => {
                        self.fun.last_expr_reg = Some(reg.name);
                        self.fun.last_expr_ty = Some(reg.ty.clone());
                    }
                    None => break,
                }
            }
        }

        // Foreign destructor cleanup: emit OnExit calls before loop exit
        self.emit_on_exit_cleanup(out, "  ");

        if !self.fun.terminated {
            writeln!(out, "  br label %post").ok();
        }
        writeln!(out, "post:").ok();
        // 2026-10-22: term branches here; its terminated flag describes the
        // body predecessor, not this live convergence block. Lazy predicates
        // must evaluate the gate here rather than inherit that stale flag.
        self.fun.terminated = false;
        self.fun.cur_block = Some("post".to_string());
        // 2026-12-26 (#336): an early term can reach this join without
        // executing the statements that populated the state load cache.
        // Begin the convergence check with loads that dominate all its uses.
        self.fun.invalidate_state_value_cache();
        // 2026-10-05 (callable-txn convergence): the postcondition is the
        // convergence GOAL — satisfied → done (return), else → loop (body
        // re-runs). Unconditional for callable txns.
        if !matches!(txn.contract.post_condition, Expr::Bool(true)) {
            // 2026-10-15 (gate term binding): the postcondition's `term`
            // reads the txn's RESULT slot (`%result` — where `term <val>`
            // stores), TYPED with the declared return type. Previously
            // `term` fell to the global-identifier fallback (`@term` —
            // never declared or written anywhere) and generic contract
            // calls (`is_ok(term)` over `Result<T, E>`) saw an Int-typed
            // argument, failed monomorphization unification, and emitted
            // bare i64 calls to never-defined generics — undefined symbols
            // at link. dir.bv's `dir_loop` is the first program to exercise
            // a generic-Result contract through a callable-txn gate (defn
            // contracts never emit gates). The declared type drives both
            // the load's IR shape (the boxed handle is i64 either way) and
            // the type-level unification. To undo: delete this binding —
            // the gate regresses to `@term` loads and bare generic calls.
            let term_ty = txn.outputs.first().cloned().or_else(|| {
                txn.output_type
                    .as_ref()
                    .and_then(|ot| ot.all_types().first().cloned())
            });
            if let Some(ty) = &term_ty {
                self.fun
                    .let_bindings
                    .insert("term".to_string(), "%result".to_string());
                // %result IS an alloca — register it so the identifier arm
                // emits a LOAD (typed unbox path) instead of passing the
                // slot pointer raw (`call i64 @is_ok(ptr %result)`).
                self.fun.let_binding_allocas.insert("%result".to_string());
                self.fun
                    .let_binding_types
                    .insert("term".to_string(), ty.clone());
                self.fun
                    .let_original_types
                    .insert("term".to_string(), ty.clone());
            }
            let cond = self.emit_expr(out, &txn.contract.post_condition, "  ");
            if term_ty.is_some() {
                self.fun.let_bindings.remove("term");
                self.fun.let_binding_types.remove("term");
                self.fun.let_original_types.remove("term");
            }
            let i1 = format!("%pc{}", self.fun.txn_counter);
            self.fun.txn_counter += 1;
            if cond.ty == Type::bool_() {
                writeln!(out, "  {} = trunc i8 {} to i1", i1, cond).ok();
            } else {
                writeln!(out, "  {} = icmp ne i64 {}, 0", i1, cond).ok();
            }
            writeln!(out, "  br i1 {}, label %done, label %loop", i1).ok();
        } else {
            writeln!(out, "  br label %done").ok();
        }

        writeln!(out, "done:").ok();
        if has_return {
            let ret = format!("%ret{}", self.fun.txn_counter);
            self.fun.txn_counter += 1;
            writeln!(out, "  {} = load {}, ptr %result, align 8", ret, ret_llvm).ok();
            writeln!(out, "  ret {} {}", ret_llvm, ret).ok();
        } else {
            writeln!(out, "  ret void").ok();
        }
        writeln!(out, "}}").ok();

        self.fun.callable_txn_result = None;
        self.fun.callable_txn_post_label = None;
        self.fun.in_callable_txn = false;
        self.fun.stateless_body = false;
        self.fun.param_slots.clear();
    }

    //
    // WHY both br...unreachable AND @llvm.assume / !range are needed:
    //   Two distinct correctness requirements: (1) If the precondition is false,
    //   the program must stop — unreachable tells LLVM the false path is dead
    //   and enables fold elimination. (2) If the precondition is true, LLVM must
    //   know the bound so it can optimize subsequent loads/stores. The
    //   br...unreachable establishes the contract violation as UB (LLVM can DCE
    //   the entire tick). The assumption/range gives the optimizer a known bound.
    //
    // 2026-12-16 (#297): The true edge establishes the emitted predicate
    // on the sampled value. An upper bound alone does not establish a zero
    // floor for a reload. The former reload attached [0, bound), producing
    // an empty range for n < 0 and excluding legitimate negative values.
    // Keep independently established field ranges at their existing emitter.
    pub(super) fn emit_precondition_check(&mut self, out: &mut String, pre: &Expr, indent: &str) {
        // 2026-11-16 (async-events undefined-value fix): the guard is the first
        // place in a fresh function that resolves field identifiers to SSA
        // registers. The loop register maps (phi_field_regs, backedge_field_regs,
        // pending_phi_backedge, last_val_temps) may still hold entries from a
        // PREVIOUS function's loop (the single-node main fold populates them
        // at counter.rs:249; the per-txn clears at mod.rs:8336 only run at the
        // END of the next emission — too late). A stale entry resolves the
        // guard's field to a register defined only in the other function
        // (`%flc8` in `txn_run`'s `[i < 1]` → `use of undefined value`). Clear
        // here, before any identifier read: the body emission below re-populates
        // the maps for this function's loop (counter.rs registers the header
        // phis AFTER the guard), so the guard correctly falls back to the %State
        // load — the entry-block value.
        self.fun.phi_field_regs.clear();
        self.fun.backedge_field_regs.clear();
        self.fun.pending_phi_backedge.clear();
        self.fun.last_val_temps.clear();
        self.fun.last_val_types.clear();
        let cond = self.emit_expr(out, pre, indent);
        let i1 = format!("%pi{}", self.fun.txn_counter);
        self.fun.txn_counter += 1;
        if cond.ty == Type::bool_() {
            // 2026-07-14: bool is i8 — trunc to i1 for br/assume
            writeln!(out, "{}{} = trunc i8 {} to i1", indent, i1, cond).ok();
        } else {
            writeln!(out, "{}{} = icmp ne i64 {}, 0", indent, i1, cond).ok();
        }
        let panic_l = format!("pp{}", self.fun.txn_counter);
        self.fun.txn_counter += 1;
        let safe_l = format!("ps{}", self.fun.txn_counter);
        self.fun.txn_counter += 1;
        writeln!(
            out,
            "{}br i1 {}, label %{}, label %{}",
            indent, i1, safe_l, panic_l
        )
        .ok();
        writeln!(out, "{}{}:", indent, panic_l).ok();
        writeln!(out, "{}  unreachable", indent).ok();
        writeln!(out, "{}{}:", indent, safe_l).ok();
        writeln!(out, "{}call void @llvm.assume(i1 {})", indent, i1).ok();
    }

    //
    // WHY preconditions are extracted into separate @pre_* functions:
    //   The fast-path registry (try_projection_fast_path) and the main dispatch
    //   loop both need to check the same precondition before deciding whether to
    //   fire a txn. Extracting it into @pre_*(ptr) avoids duplicating the
    //   check IR across 7+ dispatch paths (folded, SSA, reactor, parallel, etc.).
    //   LLVM will inline @pre_* into its single caller (alwaysinline), so there
    //   is zero runtime cost — the extraction is purely an IR-size optimization
    //   during codegen, not a runtime abstraction.
    //
    // WHY ptr noalias nocapture on ptr:
    //   noalias tells LLVM that no other pointer aliases %state during @pre_*'s
    //   execution — enables load/store reordering and redundant load elimination
    //   across the call boundary. nocapture means @pre_* does not store %state
    //   in a global or return it, which lets LLVM's -mem2reg promote stack
    //   allocas that would otherwise escape to the @pre_* call.
    pub(super) fn emit_pre_function(
        &mut self,
        out: &mut String,
        txn: &crate::ast::Transaction,
        name: &str,
    ) {
        if matches!(txn.contract.pre_condition, Expr::Bool(true)) {
            return;
        }
        // 2026-08-06 (beginprogram plan): the precondition may read the node's
        // `@briev_begin_<name>` entry flag — set the txn name so
        // `Expr::BeginProgram` resolves it.
        self.fun.txn_name = name.to_string();
        // SPEC §2.4: a pre_ function evaluates the node's own precondition, so
        // it carries the node's numeric licence.
        self.fun
            .set_callable_float_licence(FloatLicence::from_names(
                txn.modifiers.iter().map(|m| m.name.as_str()),
            ));
        self.fun.destination_owner = Some(format!("txn:{name}"));
        // 2026-07-04: Use #7 (memory(readonly)) for @pre_* functions.
        // Precondition expressions never write to %State — they only read
        // state fields via GEP+load. readonly tells LLVM the function has
        // no memory writes, enabling CSE of redundant pre_ calls and load
        // hoisting past precondition checks.
        // Other paths: #0 for definitions and callable txns (they may read
        // and write through %state), #2 for reactor_tick (always writes
        // the state copy), #3 for @main (writes through reactor tick loop).
        // 2026-07-04: Use #10 (argmemonly + readonly) for @pre_*.
        // Precondition functions never write to %State and never access
        // @link trigger globals. argmemonly + readonly is the tightest
        // constraint — tells LLVM the function only reads memory through
        // its pointer arguments.
        writeln!(
            out,
            "define internal i8 @pre_{}({}) #10 {{",
            name, self.ctx.state_ptr_param
        )
        .ok();
        writeln!(out, "  entry:").ok();
        self.fun.restart_register_names();
        self.fun.clear_locals();
        // 2026-06-27: Clear ssa_old int/float regs so identifier lookups fall
        // through to GEP+load from %state. Without this, stale entries from a
        // prior emit (main function) produce forward references to registers
        // not defined in this function (precompute_sum: %t28 undefined).
        self.fun.ssa_old_int_regs.clear();
        self.fun.ssa_old_float_regs.clear();
        // 2026-10-25: a prior body may have terminated. Lazy logical
        // evaluation treats a stale terminated=true as "RHS is unreachable"
        // and folds the whole pre guard to 0, dropping the node (nbody init).
        self.fun.terminated = false;
        self.fun.cur_block = Some("entry".to_string());
        let cond = self.emit_expr(out, &txn.contract.pre_condition, "  ");
        if cond.ty == Type::bool_() {
            writeln!(out, "  ret i8 {}", cond).ok();
        } else {
            let i1 = format!("%ri{}", self.fun.txn_counter);
            self.fun.txn_counter += 1;
            let i8_reg = format!("%r8{}", self.fun.txn_counter);
            self.fun.txn_counter += 1;
            writeln!(out, "  {} = icmp ne i64 {}, 0", i1, cond).ok();
            writeln!(out, "  {} = zext i1 {} to i8", i8_reg, i1).ok();
            writeln!(out, "  ret i8 {}", i8_reg).ok();
        }
        writeln!(out, "}}").ok();
    }

    //
    // WHY async bodies have their own function with noalias nocapture ptr:
    //   Async dispatch spawns concurrent evaluation of multiple txns. Each async
    //   task operates on the same ptr but with thread-level interleaving
    //   guarantees (barriers between reads and writes). Giving each async body
    //   its own LLVM function with noalias nocapture per-task allows ThreadSanitizer
    //   and LLVM's alias analysis to reason about independent regions within %State.
    //   Without the separate function, the inlined barrier call sites would appear
    //   as unstructured control flow that LLVM cannot analyze for race conditions.
    //
    // WHY the pre-check + body structure mirrors the sequential path:
    //   Async txns have the same contract semantics as sequential ones — the
    //   precondition must be checked (contracts are not a "correctness tax"),
    //   and the body must execute atomically with respect to the pre-check.
    //   Mirroring the sequential emit ensures identical semantics under both
    //   dispatch strategies. The only difference is the function boundary, which
    //   enables the async runtime to call each body independently.
    pub(super) fn emit_async_body(
        &mut self,
        out: &mut String,
        txn: &crate::ast::Transaction,
        name: &str,
    ) {
        // 2026-08-06 (beginprogram plan): the precondition may read the node's
        // `@briev_begin_<name>` entry flag — bind the txn name for the body's
        // precondition check.
        self.fun.txn_name = name.to_string();
        // SPEC §2.4: the async body is the node's body, so it inherits the
        // node's numeric licence.
        self.fun
            .set_callable_float_licence(FloatLicence::from_names(
                txn.modifiers.iter().map(|m| m.name.as_str()),
            ));
        self.fun.destination_owner = Some(format!("txn:{name}"));
        self.fun.item_post = Some(txn.contract.post_condition.clone());
        let async_name = format!("async_body_{}", name);
        let async_attr = "#0".to_string();
        writeln!(
            out,
            "define void @{}({}) local_unnamed_addr {} {{",
            async_name, self.ctx.state_ptr_param, async_attr
        )
        .ok();
        writeln!(out, "  entry:").ok();
        self.fun.restart_register_names();
        self.fun.clear_locals();
        // 2026-06-27: Clear ssa_old int/float regs so identifier lookups fall
        // through to GEP+load from %state (same rationale as emit_pre_function).
        self.fun.ssa_old_int_regs.clear();
        self.fun.ssa_old_float_regs.clear();
        // 2026-10-25: reset the terminated latch before lazy precondition
        // evaluation; a stale true folds `beginprogram && ...` to 0.
        self.fun.terminated = false;
        self.fun.cur_block = Some("entry".to_string());
        let cond = self.emit_expr(out, &txn.contract.pre_condition, "  ");
        let i1 = if cond.ty == Type::bool_() {
            let b = format!("%ric{}", self.fun.txn_counter);
            self.fun.txn_counter += 1;
            writeln!(out, "  {} = trunc i8 {} to i1", b, cond).ok();
            b
        } else {
            let i1 = format!("%ri{}", self.fun.txn_counter);
            self.fun.txn_counter += 1;
            writeln!(out, "  {} = icmp ne i64 {}, 0", i1, cond).ok();
            i1
        };
        self.emit_trace_node(out, "  ", Some(&i1), txn);
        let txn_fire_l = format!("txn_fire_{}", self.fun.txn_counter + 1);
        writeln!(
            out,
            "  br i1 {}, label %{}, label %{}_done",
            i1, txn_fire_l, async_name
        )
        .ok();
        writeln!(out, "{}:", txn_fire_l).ok();
        self.fun.terminated = false;
        self.fun.returns_i64 = false;
        self.fun.fn_ret_ty = "void".to_string();
        // 2026-08-16 (multi-node internal fold, Direction 3): an async worker
        // whose whole bounded pass is folded into @txn_<name> (a noinline
        // countdown) just calls it once per pass instead of inlining the body.
        if self.ctx.internal_fold_txns.contains(name) {
            writeln!(out, "  call void @txn_{}(ptr %state)", name).ok();
            writeln!(out, "  br label %{}_done", async_name).ok();
            writeln!(out, "{}_done:", async_name).ok();
            writeln!(out, "  ret void").ok();
            writeln!(out, "}}").ok();
            return;
        }
        // 2026-08-31 (plan abv-gpu-by-default): an ACCEL kernel body must go
        // through its dispatch wrapper (@txn_<name> — lazy runtime init +
        // device/verdict gate + launch + counter fast-forward), NOT be
        // inlined here. The async path (2026-08-26) postdates the accel work
        // and silently bypassed the wrapper — programs ran CPU-only with the
        // wrapper functions dead in the module.
        if self.accel_kernel_idx.contains_key(name) {
            writeln!(out, "  call void @txn_{}(ptr %state)", name).ok();
            writeln!(out, "  br label %{}_done", async_name).ok();
            writeln!(out, "{}_done:", async_name).ok();
            writeln!(out, "  ret void").ok();
            writeln!(out, "}}").ok();
            return;
        }
        // 2026-10-16 (flaw 4 → S4): async workers inlining their node body
        // here get the shared prologue (default opts = predeclare only, the
        // allocas land at the top of the txn_fire_N block — entry is taken by
        // the precondition branch, so it dominates every guard block).
        self.emit_body_prologue(out, &txn.body, PrologueOpts::default(), None);
        for s in &txn.body {
            if self.fun.terminated {
                break;
            }
            emit_statement(self, out, s, "  ");
        }
        // 2026-08-04 (term-termination-diagnostics): REWRITTEN from the
        // 2026-07-19 "always branch" version. The void value-form term now
        // emits a real terminator (`ret void` in this void async fn), so this
        // convergence branch is emitted only when the body did NOT terminate.
        // The 2026-07-19 version emitted an unconditional br that left the
        // block dangling whenever the body ended in a terminator.
        if !self.fun.terminated {
            writeln!(out, "  br label %{}_done", async_name).ok();
        }
        writeln!(out, "{}_done:", async_name).ok();
        writeln!(out, "  ret void").ok();
        writeln!(out, "}}").ok();
    }

    //
    // WHY bodies are concatenated (not analyzed for dependencies):
    //   Fused txns come from the fusion pass, which has already proven that txn A
    //   and txn B have non-conflicting read/write sets (their union is conflict-
    //   free). Concatenation is correct because the fusion analysis already did the
    //   dependency work — re-analyzing at emit time would duplicate that analysis
    //   and risk desynchronizing with the fusion pass. The fusion pass guarantees
    //   no false dependencies between A's state mutations and B's, so straight-line
    //   concatenation is safe.
    //
    // WHY terminators (term/term!/escape) are filtered out:
    //   In a fused pair, A's terminator would prevent B from executing. The fusion
    //   analysis verified that A cannot terminate before B runs (both preconditions
    //   must be satisfied simultaneously), so A's terminator is dead code in the
    //   fused context. Filtering it avoids emitting unreachable IR that would
    //   confuse LLVM's control-flow analysis (specifically the structurizercfg pass).
    //
    // WHY a single ptr is shared:
    //   A and B operate on the same %State struct. Creating separate %State allocas
    //   would require merging them after both bodies execute, which would need
    //   explicit memcpy — defeating the purpose of fusion by doubling memory
    //   traffic. A single pointer is correct because the fusion pass guaranteed
    //   that A and B do not conflict on any state field.
    pub(super) fn emit_fused(
        &mut self,
        out: &mut String,
        a: &crate::ast::Transaction,
        b: &crate::ast::Transaction,
        name: &str,
    ) {
        let body_a: Vec<Statement> = a
            .body
            .iter()
            .filter(|s| {
                !matches!(
                    s,
                    Statement::Term(..)
                        | Statement::EndProgram(..)
                        | Statement::Rollback(_)
                        | Statement::Tail(_)
                )
            })
            .cloned()
            .collect();
        let combined: Vec<Statement> = body_a.into_iter().chain(b.body.iter().cloned()).collect();
        let fused_attr = "#0";
        writeln!(
            out,
            "define void @{}(ptr noalias nocapture align 8 %state) local_unnamed_addr {} {{",
            name, fused_attr
        )
        .ok();
        writeln!(out, "  entry:").ok();
        self.fun.begin_function();
        self.fun.clear_locals();
        self.allocate_sret_entry_slots(out, &combined);
        self.fun.terminated = false;
        self.fun.returns_i64 = false;
        self.fun.fn_ret_ty = "void".to_string();
        for s in &combined {
            if self.fun.terminated {
                break;
            }
            emit_statement(self, out, s, "  ");
        }
        if !self.fun.terminated {
            writeln!(out, "  ret void").ok();
        }
        writeln!(out, "}}").ok();
    }

    pub(super) fn emit_fused_composed(&mut self, out: &mut String, body: &[Statement], name: &str) {
        let fused_attr = "#0";
        writeln!(
            out,
            "define void @{}({}) local_unnamed_addr {} {{",
            name, self.ctx.state_ptr_param, fused_attr
        )
        .ok();
        writeln!(out, "  entry:").ok();
        self.fun.begin_function();
        self.fun.clear_locals();
        self.allocate_sret_entry_slots(out, body);
        self.fun.terminated = false;
        self.fun.returns_i64 = false;
        self.fun.fn_ret_ty = "void".to_string();
        for s in body {
            if self.fun.terminated {
                break;
            }
            emit_statement(self, out, s, "  ");
        }
        if !self.fun.terminated {
            writeln!(out, "  ret void").ok();
        }
        writeln!(out, "}}").ok();
    }
}

/// 2026-10-13 (static trait-constrained generics, SPEC §8.6, S6): apply a
/// type-param → concrete substitution through an OutputType (the generic
/// return `-> T` becomes `-> Tally` in a specialization).
fn substitute_output_type(
    ot: &crate::ast::top::OutputType,
    subst: &std::collections::HashMap<String, crate::ast::Type>,
) -> crate::ast::top::OutputType {
    use crate::ast::top::OutputType;
    match ot {
        OutputType::Single(ty) => {
            OutputType::Single(crate::typechecker::substitute_type(ty, subst))
        }
        OutputType::Union(items) => OutputType::Union(
            items
                .iter()
                .map(|o| substitute_output_type(o, subst))
                .collect(),
        ),
        OutputType::Tuple(items) => OutputType::Tuple(
            items
                .iter()
                .map(|o| substitute_output_type(o, subst))
                .collect(),
        ),
        OutputType::Array(inner) => {
            OutputType::Array(Box::new(substitute_output_type(inner, subst)))
        }
        OutputType::Named(name, inner) => {
            OutputType::Named(name.clone(), Box::new(substitute_output_type(inner, subst)))
        }
    }
}

/// Map a Briev signal name (e.g. "SIGWINCH", "SIGINT") to its POSIX number.
fn sig_number(name: &str) -> i32 {
    match name {
        "SIGHUP" => 1,
        "SIGINT" => 2,
        "SIGQUIT" => 3,
        "SIGILL" => 4,
        "SIGTRAP" => 5,
        "SIGABRT" => 6,
        "SIGBUS" => 7,
        "SIGFPE" => 8,
        "SIGKILL" => 9,
        "SIGUSR1" => 10,
        "SIGSEGV" => 11,
        "SIGUSR2" => 12,
        "SIGPIPE" => 13,
        "SIGALRM" => 14,
        "SIGTERM" => 15,
        "SIGSTKFLT" => 16,
        "SIGCHLD" => 17,
        "SIGCONT" => 18,
        "SIGSTOP" => 19,
        "SIGTSTP" => 20,
        "SIGTTIN" => 21,
        "SIGTTOU" => 22,
        "SIGURG" => 23,
        "SIGXCPU" => 24,
        "SIGXFSZ" => 25,
        "SIGVTALRM" => 26,
        "SIGPROF" => 27,
        "SIGWINCH" => 28,
        "SIGIO" => 29,
        "SIGPWR" => 30,
        "SIGSYS" => 31,
        _ => 0,
    }
}

struct ExportWrapperArgs<'a> {
    definition: &'a crate::ast::Definition,
    needs_state: bool,
    boundary_types: Option<&'a [String]>,
    has_prefix: bool,
}

struct ExportWrapperCallSpec<'a> {
    definition: &'a crate::ast::Definition,
    needs_state: bool,
    boundary_types: Option<&'a [String]>,
    hoisted: &'a [String],
    carriers: &'a [String],
}

/// Inputs for one `#export` boundary wrapper.
/// 2026-11-12 (H5 phase A): per-call emission data for `emit_transaction`.
/// Same contract as `DefinitionEmitSpec` — HIR body from the analysis,
/// `None` = AST emission.
pub(super) struct TransactionEmitSpec<'a> {
    pub(super) txn: &'a crate::ast::Transaction,
    pub(super) hir_body: Option<&'a [crate::hir::stmt::HirStmt]>,
}

/// 2026-11-12 (H5 phase A): per-call emission data for `emit_definition`.
/// The HIR body comes straight from the analysis (unique top-level defns;
/// `None` = AST emission), replacing the backend-wide `hir_stmt_bodies` map.
pub(super) struct DefinitionEmitSpec<'a> {
    pub(super) definition: &'a crate::ast::Definition,
    pub(super) needs_state: bool,
    pub(super) hir_body: Option<&'a [crate::hir::stmt::HirStmt]>,
    /// True only when `hir_body` is the exact final-HIR body the fact layer
    /// was built from (not a specialized/stale body). Range-fact consumers
    /// must fail closed otherwise: freshly minted NodeIds can collide with an
    /// unrelated callable's ids in the shared fact layer.
    pub(super) hir_facts_aligned: bool,
}

struct ExportWrapperSpec<'a> {
    definition: &'a crate::ast::Definition,
    ll_name: &'a str,
    ll_ret_ty: &'a str,
    needs_state: bool,
}

impl LlvmBackend {
    fn emit_export_boundary_wrapper(&mut self, out: &mut String, spec: ExportWrapperSpec<'_>) {
        let d = spec.definition;
        let Some(export_name) = Self::get_export_name(&d.modifiers) else {
            return;
        };
        let boundary_types = self.export_boundary_parameter_types(&d.name, &d.parameters);
        // 2026-11-12 (FFI callback ABI): a fn-typed parameter of an EXPORTED
        // function arrives as a flat C function pointer, but Briev's internal
        // values are closure slots `[fn_ptr, caps..]` called as `(slot, args)`.
        // Adapting here — instead of changing the internal convention — lets a
        // host callback work while internal Briev closures keep their
        // semantics unchanged.
        let callbacks = callback_params(d);
        for (index, arity) in &callbacks {
            Self::emit_c_callback_trampoline(out, &callback_symbol(&export_name, *index), *arity);
        }
        writeln!(out, "define dso_local {} @{}(", spec.ll_ret_ty, export_name).ok();
        if spec.needs_state {
            write!(out, "{}", self.ctx.state_ptr_param).ok();
        }
        for (i, (_, fallback_ty)) in d.parameters.iter().enumerate() {
            if spec.needs_state || i > 0 {
                write!(out, ", ").ok();
            }
            let ty = boundary_type(&boundary_types, i, fallback_ty, self);
            write!(out, "{} %arg{}", ty, i).ok();
        }
        writeln!(out, ") local_unnamed_addr #0 {{").ok();
        // Materialise one closure slot per callback parameter: slot[0] is the
        // Briev-ABI trampoline, slot[1] is the host's C pointer.
        for (index, _) in &callbacks {
            let slot = format!("%cb{}", index);
            writeln!(out, "  {} = alloca [2 x i64], align 8", slot).ok();
            let slot_p = self.fun.gen_reg();
            writeln!(out, "  {} = getelementptr i64, ptr {}, i64 0", slot_p, slot).ok();
            let tramp = self.fun.gen_reg();
            writeln!(
                out,
                "  {} = ptrtoint ptr @{} to i64",
                tramp,
                callback_symbol(&export_name, *index)
            )
            .ok();
            writeln!(out, "  store i64 {}, ptr {}, align 8", tramp, slot_p).ok();
            let host_p = self.fun.gen_reg();
            writeln!(out, "  {} = getelementptr i64, ptr {}, i64 1", host_p, slot).ok();
            let host = self.fun.gen_reg();
            writeln!(out, "  {} = ptrtoint ptr %arg{} to i64", host, index).ok();
            writeln!(out, "  store i64 {}, ptr {}, align 8", host, host_p).ok();
        }
        write!(out, "  %res = call {} @{}(", spec.ll_ret_ty, spec.ll_name).ok();
        if spec.needs_state {
            write!(out, "ptr %state").ok();
        }
        for (i, (_, fallback_ty)) in d.parameters.iter().enumerate() {
            if spec.needs_state || i > 0 {
                write!(out, ", ").ok();
            }
            let ty = boundary_type(&boundary_types, i, fallback_ty, self);
            let value = if callbacks.iter().any(|(index, _)| *index == i) {
                format!("ptr %cb{}", i)
            } else {
                format!("%arg{}", i)
            };
            write!(out, "{} {}", ty, value).ok();
        }
        writeln!(out, ")").ok();
        writeln!(out, "  ret {} %res", spec.ll_ret_ty).ok();
        writeln!(out, "}}").ok();
    }

    /// Emit the bridge between Briev's closure ABI and a host C callback.
    ///
    /// Signature `(ptr %env, i64 a0..aN) -> i64` matches how Briev calls a
    /// closure value (env first, i64 arguments, i64 result). The host pointer
    /// lives at `env[1]`, so the trampoline loads it and makes a FLAT C call —
    /// exactly the `int64_t (*)(int64_t)` shape the binding generators
    /// advertise.
    fn emit_c_callback_trampoline(out: &mut String, symbol: &str, arity: usize) {
        write!(out, "define internal i64 @{}(ptr %env", symbol).ok();
        for i in 0..arity {
            write!(out, ", i64 %a{}", i).ok();
        }
        writeln!(out, ") {{").ok();
        writeln!(out, "  %pp = getelementptr i64, ptr %env, i64 1").ok();
        writeln!(out, "  %fp = load i64, ptr %pp, align 8").ok();
        writeln!(out, "  %fn = inttoptr i64 %fp to ptr").ok();
        write!(out, "  %r = call i64 %fn(").ok();
        for i in 0..arity {
            if i > 0 {
                write!(out, ", ").ok();
            }
            write!(out, "i64 %a{}", i).ok();
        }
        writeln!(out, ")").ok();
        writeln!(out, "  ret i64 %r").ok();
        writeln!(out, "}}").ok();
    }

    /// Internal symbol for a top-level `export` whose current hidden ABI is
    /// exactly the public one. Unsupported shapes keep the direct-symbol path.
    pub(super) fn top_level_export_internal_symbol(
        &self,
        d: &crate::ast::Definition,
    ) -> Option<String> {
        if Self::get_export_name(&d.modifiers).is_some() {
            return None;
        }
        if self.ctx.defn_sret.contains(&d.name) || self.ctx.defn_object_sret.contains(&d.name) {
            return None;
        }
        if self.plain_context_active() && self.ctx.defn_takes_plain(&d.name) {
            return None;
        }
        Some(format!("{}__briev_internal", d.name))
    }

    pub(super) fn emit_top_level_export_wrapper(
        &mut self,
        out: &mut String,
        d: &crate::ast::Definition,
        internal: &str,
        needs_state: bool,
    ) {
        let ret_ty = self.definition_ret_abi_ty(d);
        let boundary_types = self.export_boundary_parameter_types(&d.name, &d.parameters);
        let visibility = if self.ctx.is_shared_lib {
            "dso_local "
        } else {
            ""
        };
        let hoisted = self
            .ctx
            .defn_hoisted_sret
            .get(&d.name)
            .cloned()
            .unwrap_or_default();
        let carriers = self
            .ctx
            .generalized_destination_ownership
            .recursive_carrier_obligations(&d.name);
        // 2026-11-12 (FFI callback ABI): a fn-typed param of an `export defn`
        // arrives as a flat C function pointer, but internally a fn value is a
        // closure slot called as (slot, args). Bridge them with a trampoline.
        let callbacks = callback_params(d);
        for (index, arity) in &callbacks {
            Self::emit_c_callback_trampoline(out, &callback_symbol(&d.name, *index), *arity);
        }
        write!(out, "define {}{} @{}(", visibility, ret_ty, d.name).ok();
        self.write_export_wrapper_args(
            out,
            ExportWrapperArgs {
                definition: d,
                needs_state,
                boundary_types: boundary_types.as_deref(),
                has_prefix: false,
            },
            &[],
        );
        writeln!(out, ") local_unnamed_addr #0 {{").ok();
        // One closure slot per callback: slot[0] is the trampoline (Briev ABI),
        // slot[1] is the host's flat C pointer.
        for (index, _) in &callbacks {
            writeln!(out, "  %cbslot{index} = alloca [2 x i64], align 8").ok();
            writeln!(
                out,
                "  %cbtramp{index} = ptrtoint ptr @{} to i64",
                callback_symbol(&d.name, *index)
            )
            .ok();
            writeln!(
                out,
                "  %cbz{index} = getelementptr i64, ptr %cbslot{index}, i64 0"
            )
            .ok();
            writeln!(out, "  store i64 %cbtramp{index}, ptr %cbz{index}, align 8").ok();
            writeln!(out, "  %cbhost{index} = ptrtoint ptr %arg{index} to i64").ok();
            writeln!(
                out,
                "  %cbo{index} = getelementptr i64, ptr %cbslot{index}, i64 1"
            )
            .ok();
            writeln!(out, "  store i64 %cbhost{index}, ptr %cbo{index}, align 8").ok();
        }
        let hoisted_slots: Vec<String> = hoisted
            .iter()
            .enumerate()
            .map(|(index, callee)| {
                let slot = format!("%hsrt{index}");
                let words = self.enum_image_words_for_defn(callee);
                writeln!(out, "  {slot} = alloca i64, i64 {words}").ok();
                slot
            })
            .collect();
        let carrier_slots: Vec<String> = carriers
            .iter()
            .enumerate()
            .map(|(index, carrier)| {
                let slot = format!("%carrier_slot{index}");
                let words = d
                    .parameters
                    .get(carrier.param_index)
                    .map(|(_, ty)| self.enum_image_words(Some(ty)))
                    .unwrap_or(2);
                writeln!(out, "  {slot} = alloca i64, i64 {words}").ok();
                slot
            })
            .collect();
        if ret_ty == "void" {
            write!(out, "  call void @{}(", internal).ok();
        } else {
            write!(out, "  %res = call {} @{}(", ret_ty, internal).ok();
        }
        self.write_export_wrapper_call_args(
            out,
            ExportWrapperCallSpec {
                definition: d,
                needs_state,
                boundary_types: boundary_types.as_deref(),
                hoisted: &hoisted_slots,
                carriers: &carrier_slots,
            },
            &callbacks,
        );
        writeln!(out, ")").ok();
        if ret_ty == "void" {
            writeln!(out, "  ret void").ok();
        } else {
            writeln!(out, "  ret {} %res", ret_ty).ok();
        }
        writeln!(out, "}}").ok();
    }

    fn write_export_wrapper_call_args(
        &self,
        out: &mut String,
        spec: ExportWrapperCallSpec<'_>,
        callbacks: &[(usize, usize)],
    ) {
        if spec.needs_state {
            write!(out, "{}", self.ctx.state_ptr_param).ok();
        }
        for (i, slot) in spec.hoisted.iter().chain(spec.carriers.iter()).enumerate() {
            if spec.needs_state || i > 0 {
                write!(out, ", ").ok();
            }
            write!(out, "ptr {slot}").ok();
        }
        let has_hidden = !spec.hoisted.is_empty() || !spec.carriers.is_empty();
        // State was already written above; only the comma/separator state is
        // needed for the remaining parameters.
        self.write_export_wrapper_args(
            out,
            ExportWrapperArgs {
                definition: spec.definition,
                needs_state: false,
                boundary_types: spec.boundary_types,
                has_prefix: spec.needs_state || has_hidden,
            },
            callbacks,
        );
    }

    fn write_export_wrapper_args(
        &self,
        out: &mut String,
        spec: ExportWrapperArgs<'_>,
        callbacks: &[(usize, usize)],
    ) {
        if spec.needs_state {
            write!(out, "{}", self.ctx.state_ptr_param).ok();
        }
        for (i, (_, fallback_ty)) in spec.definition.parameters.iter().enumerate() {
            if spec.needs_state || spec.has_prefix || i > 0 {
                write!(out, ", ").ok();
            }
            let ty = spec
                .boundary_types
                .and_then(|types| types.get(i))
                .cloned()
                .unwrap_or_else(|| self.llvm_type(fallback_ty));
            // A callback parameter is passed as the adapted closure slot.
            let value = if callbacks.iter().any(|(index, _)| *index == i) {
                format!("%cbslot{}", i)
            } else {
                format!("%arg{}", i)
            };
            write!(out, "{} {}", ty, value).ok();
        }
    }

    /// Parameter LLVM types from the frozen export boundary plan. Returns
    /// `None` when the function has no plan or the plan is not a direct scalar
    /// handoff, letting the legacy AST-driven wrapper remain the fallback.
    fn export_boundary_parameter_types(
        &self,
        name: &str,
        parameters: &[(String, crate::ast::Type)],
    ) -> Option<Vec<String>> {
        let boundary = self
            .ctx
            .generalized_destination_ownership
            .export_boundary(name)?;
        let values: Vec<&crate::analysis::destination_model::BoundaryValuePlan> = boundary
            .values
            .iter()
            .filter(|value| {
                value.role == crate::analysis::destination_model::BoundaryRole::Parameter
            })
            .collect();
        if values.len() != parameters.len() {
            return None;
        }
        values
            .iter()
            .zip(parameters)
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

    /// Emit a library shim — no main function, only `__briev_init_state`
    /// and dso_local wrappers for #export functions.
    /// 2026-07-19: Emit wrappers for exported functions in shared library.
    /// In --shared mode, exported functions keep their original names (e.g., @add)
    /// with dso_local visibility. The C caller passes a %State pointer as the first
    /// argument. This is the simplest ABI; future work may add a %State-less wrapper.
    pub(super) fn emit_shared_lib_exports(&mut self, out: &mut String, items: &[TopLevel]) {
        for item in items {
            if let TopLevel::Export(e) = item {
                if let TopLevel::Definition(d) = e.inner.as_ref() {
                    // The function is already emitted by emit_definition with its
                    // original name. In --shared mode, it has dso_local visibility
                    // (set by emit_definition). No additional wrapper needed.
                    // Future: emit a wrapper that allocates %State on the caller's
                    // behalf, avoiding the need for the host to pass a state pointer.
                }
            }
        }
        writeln!(
            out,
            "define dso_local void @__briev_init_state({}) #0 {{",
            self.ctx.state_ptr_param
        )
        .ok();
        // 2026-08-09 (init kind, Phase 2): library mode seeds runtime-seeded
        // invariants before any exported function runs.
        self.emit_init_seeding_stores(out, "  ");
        writeln!(out, "  ret void").ok();
        writeln!(out, "}}").ok();
        writeln!(out, "define void @__briev_init() #0 {{").ok();
        writeln!(out, "  ret void").ok();
        writeln!(out, "}}").ok();
        writeln!(out, "define void @__briev_fini() #0 {{").ok();
        writeln!(out, "  ret void").ok();
        writeln!(out, "}}").ok();
        writeln!(out, "@llvm.global_ctors = appending global [1 x {{ i32, ptr, ptr }}] [{{ i32, ptr, ptr }} {{ i32 65535, ptr @__briev_init, ptr null }}]").ok();
    }

    /// Called when `self.ctx.library_mode` is true.

    /// 2026-08-04 (compiler-in-Briev): the LLVM ABI return type for a
    /// function. Struct/obj values are pointer handles (alloca + ptrtoint),
    /// so a function returning `List<T>` or any struct returns the i64
    /// HANDLE, not the struct ABI type — `llvm_type(List<String>)` resolves
    /// to `{ { ptr, i64 }, i64 }`, but the value emitted is the i64 pointer,
    /// which opt rejects ("defined with type 'i64' but expected '{...}'").
    pub(super) fn llvm_ret_abi_type(&self, ty: &crate::ast::Type) -> String {
        let base = match ty {
            crate::ast::Type::Custom(n) | crate::ast::Type::Applied(n, _) => n,
            _ => return self.llvm_type(ty),
        };
        // 2026-08-13 (obj value ABI): an `obj` return is the boxed i{int_bits}
        // handle (llvm_type); a StaticStruct return keeps the legacy i64 box.
        if self.ctx.obj_types.contains(base) {
            return self.llvm_type(ty);
        }
        if self.ctx.struct_types.contains_key(base) {
            "i64".to_string()
        } else {
            self.llvm_type(ty)
        }
    }

    /// 2026-10-07 (wasm32 pointer width): LLVM call-site return type for a
    /// Briev defn, matching the `define` line emitted by `emit_definition`
    /// (which uses `llvm_ret_abi_type(output)`). A call site hardcoding
    /// `call i64 @f(...)` against a `define i32 @f(...)` (Int = i{int_bits}
    /// = i32 on wasm32) is a signature mismatch that LLVM lowers to a
    /// funcref-bitcast trap stub at runtime (`..Lbriev_str_eq_bitcast_invalid`
    /// in the web-router fixture) while llc still accepts the module.
    /// Registered defns use their registered return type; unregistered
    /// (extern/frgn C) symbols keep the legacy i64 — matches the user-call
    /// path in `emit_user_call` (2026-07-14). Call sites for VOID defns must
    /// use the explicit `callee_is_void` path, not this helper.
    pub(super) fn defn_call_ret_ll(&self, name: &str) -> String {
        match self.ctx.defn_return_types.get(name).and_then(|t| t.first()) {
            Some(ty) => self.llvm_ret_abi_type(ty),
            None => "i64".to_string(),
        }
    }

    /// LLVM ABI type of a registered defn's first parameter.
    ///
    /// Mirrors `emit_definition`'s parameter emission so a call site can spell
    /// the same type the `define` line declares. Returns `i64` for unregistered
    /// symbols, matching the legacy frgn convention.
    pub(super) fn defn_first_param_ll(&self, name: &str) -> String {
        match self
            .ctx
            .defn_params
            .get(name)
            .and_then(|params| params.first())
        {
            Some(ty) => self.llvm_ret_abi_type(ty),
            None => "i64".to_string(),
        }
    }

    /// Emit the `endprogram` exit call with the callee's registered ABI.
    ///
    /// 2026-11-15 (wasm32 cross-backend gate): the call site hardcoded
    /// `call i64 @exit_prog(... i64 ...)` while `emit_definition` declares
    /// `define i32 @exit_prog(i32)` on wasm32 (Int = i{int_bits}). On x86-64 the
    /// two agree by accident, but on wasm a call whose signature disagrees with
    /// the definition lowers to a funcref-bitcast trap stub — so *every*
    /// `endprogram` trapped (`..Lexit_prog_bitcast_invalid`) instead of exiting,
    /// while the native run exited normally. Derive the return and argument
    /// types from the registered defn and narrow the i64 code with an explicit
    /// `trunc`, so the emitted IR is well-typed on every target.
    pub(super) fn emit_exit_prog_call(&mut self, out: &mut String, indent: &str, code: &str) {
        let state_arg = if self.ctx.defn_takes_state("exit_prog") {
            "ptr %state, "
        } else {
            ""
        };
        let ret_ty = self.defn_call_ret_ll("exit_prog");
        let arg_ty = self.defn_first_param_ll("exit_prog");
        let code = if arg_ty == "i64" {
            code.to_string()
        } else {
            let narrowed = self.fun.gen_reg();
            writeln!(
                out,
                "{}{} = trunc i64 {} to {}",
                indent, narrowed, code, arg_ty
            )
            .ok();
            narrowed
        };
        writeln!(
            out,
            "{}call {} @exit_prog({}{} {})",
            indent, ret_ty, state_arg, arg_ty, code
        )
        .ok();
    }

    /// 2026-10-07 (frgn void signature agreement): does `name` declare
    /// `void` in LLVM? Defns: an EMPTY registered return list. Frgns:
    /// `ResultType::is_void` — the same predicate the declare loop uses
    /// (`ResultType::is_void`, llvm/mod.rs). Every call site that emits
    /// against a symbol's declare (user calls, cast-lane `ExtCall`,
    /// frgn direct calls) consults this: `call i32 @navigate` vs
    /// `declare void @navigate` is a funcref signature mismatch that the
    /// wasm backend lowers to a trap stub (llc accepts the module, so
    /// only the mechanical IR check or a runtime probe catches it).
    pub(super) fn callee_declares_void(&self, name: &str) -> bool {
        if let Some(types) = self.ctx.defn_return_types.get(name) {
            // `-> Void` registers as `[Void]` (OutputType::Single(Void) →
            // all_types()), not `[]`. Both forms define a `void` function
            // (emit_definition: Single(Void) → llvm_ret_abi_type → "void");
            // recognize the single-Void form too, else the call site falls to
            // the named path and emits `%t = call void @f(...)` — a void
            // result given a register name, which clang rejects.
            return types.is_empty()
                || (types.len() == 1 && matches!(types[0], crate::ast::Type::Void));
        }
        self.ctx
            .frgn_map
            .get(name)
            .map(|sig| sig.result_type.is_void())
            .unwrap_or(false)
    }

    pub(super) fn emit_library_shim(
        &mut self,
        out: &mut String,
        txns: &[(String, &crate::ast::Transaction)],
    ) {
        // The #export wrappers are already emitted by emit_definition (called
        // earlier in generate()). We only need to add __briev_init_state.
        // 2026-08-03 (node bridge): __briev_init_state MUST return a
        // long-lived state pointer — the previous `alloca %State` returned a
        // stack address that dangled as soon as the call returned. It stayed
        // latent while no export touched a state field (rank.bv), but any
        // stateful export (save/read on `saved`) read garbage/crashed. The
        // library model is one state per process, so a module global is
        // correct; init_state fills it, __glue_release stays a no-op.
        writeln!(out, "@__briev_state = global %State zeroinitializer").ok();
        writeln!(
            out,
            "define dso_local i64 @__briev_init_state() local_unnamed_addr #0 {{"
        )
        .ok();
        writeln!(out, "  call void @init_state(ptr @__briev_state)").ok();
        writeln!(out, "  %ptr = ptrtoint ptr @__briev_state to i64").ok();
        writeln!(out, "  ret i64 %ptr").ok();
        writeln!(out, "}}").ok();
        // Also emit a __glue_release placeholder (no-op for arena-free bridge)
        writeln!(
            out,
            "define dso_local void @__glue_release(i64 %frame_tag) local_unnamed_addr #0 {{"
        )
        .ok();
        writeln!(out, "  ret void").ok();
        writeln!(out, "}}").ok();
        // 2026-08-03: host cancellation — raise/clear the process-global
        // flag that CancelRequested#() polls. The state pointer is accepted
        // (future: per-state flag) but unused; the flag is process-global.
        writeln!(out, "define dso_local void @__briev_set_cancel(ptr %state, i32 %flag) local_unnamed_addr #0 {{").ok();
        writeln!(
            out,
            "  store atomic i32 %flag, ptr @__briev_cancel_flag seq_cst, align 4"
        )
        .ok();
        writeln!(out, "  ret void").ok();
        writeln!(out, "}}").ok();
        writeln!(
            out,
            "define dso_local void @__briev_clear_cancel(ptr %state) local_unnamed_addr #0 {{"
        )
        .ok();
        writeln!(
            out,
            "  store atomic i32 0, ptr @__briev_cancel_flag seq_cst, align 4"
        )
        .ok();
        writeln!(out, "  ret void").ok();
        writeln!(out, "}}").ok();
    }

    /// Emit a standalone `@cell_persistent_ticks(ptr %state)` function that runs
    /// one convergence pass on each registered persistent cell. Called from the
    /// main reactor loop after `@reactor_tick`.
    pub(super) fn emit_persistent_cell_ticks(&mut self, out: &mut String) {
        // 2026-06-28: Clear let_bindings at function entry. Stale bindings from
        // the convergence loop (loop_engine.rs) leak across function boundaries
        // because let_bindings is a shared HashMap. This causes emit_expr to
        // return registers that were defined in a different basic block, producing
        // SSA dominance violations ("Instruction does not dominate all uses").
        self.fun.clear_locals();
        let names: Vec<String> = self
            .ctx
            .cell_defs
            .iter()
            .filter(|(_, c)| c.is_persistent)
            .map(|(name, _)| name.clone())
            .collect();
        if names.is_empty() {
            return;
        }

        // Emit a standalone @cell_persistent_ticks(ptr %state) that runs one
        // convergence pass on each registered persistent cell. This is called
        // from @reactor_tick (see dispatch.rs) so it fires every main loop
        // iteration regardless of which dispatch path the program takes.
        //
        // Why a separate function instead of inlining in each dispatch path?
        // The LLVM backend has 7+ dispatch strategies (folded, SSA, reactor,
        // parallel, etc.). A single tick function avoids duplicating the cell
        // evaluation logic across all of them. The function takes ptr so
        // it reads/writes the same %State struct as the rest of the program,
        // using the cell$name$field prefixed slots registered in
        // build_field_index.
        writeln!(
            out,
            "define void @cell_persistent_ticks({}) local_unnamed_addr #2 {{",
            self.ctx.state_ptr_param
        )
        .ok();
        writeln!(out, "  entry:").ok();

        let prev_state = self.fun.state_reg_name.clone();
        self.fun.state_reg_name = "%state".to_string();

        for name in &names {
            let cell = self.ctx.cell_defs.get(name).unwrap().clone();

            // Evaluate internal triggers before running transactions
            for trg in &cell.internal_triggers {
                let trg_key = format!("cell${}${}", name, trg.name);
                let trg_idx_opt = self.ctx.field_index_map.get(&trg_key).copied();
                if let Some(trg_idx) = trg_idx_opt {
                    let trg_ll_ty = self.ctx.field_types[trg_idx].clone();
                    // 2026-07-14: Trigger LinkRef removed; use TtyReadKey# for all trigger reads
                    let read_expr = crate::ast::Expr::Call("TtyReadKey#".to_string(), vec![], None);
                    let result = self.emit_expr(out, &read_expr, "  ");
                    let conv = format!("%cit_{}_{}", self.fun.txn_counter, trg.name);
                    self.fun.txn_counter += 1;
                    // tty_read_key returns i64; trunc to match the state slot's type
                    let ll_storage_ty = &trg_ll_ty;
                    if ll_storage_ty == "i8" {
                        writeln!(out, "  {} = trunc i64 {} to i8", conv, result.name).ok();
                    } else {
                        // i32 for Char, i64 for Int, etc.
                        writeln!(
                            out,
                            "  {} = trunc i64 {} to {}",
                            conv, result.name, ll_storage_ty
                        )
                        .ok();
                    }
                    let gep = format!("%cit_gep_{}_{}", self.fun.txn_counter, trg.name);
                    self.fun.txn_counter += 1;
                    writeln!(
                        out,
                        "  {} = getelementptr %State, ptr %state, i32 0, i32 {}",
                        gep, trg_idx
                    )
                    .ok();
                    writeln!(out, "  store {} {}, ptr {}, align 1", trg_ll_ty, conv, gep).ok();
                }
            }

            for txn in &cell.transactions {
                let pre = Self::rewrite_cell_identifiers(&txn.contract.pre_condition, name);
                let cond = self.emit_expr(out, &pre, "  ");

                let fire_l = format!(".cpt_{}_{}", name, txn.name);
                let skip_l = format!(".cpt_{}_{}_s", name, txn.name);

                let cond_i1 = {
                    let r = format!("%cpct_{}_{}", name, txn.name);
                    self.fun.txn_counter += 1;
                    if cond.ty == Type::bool_() {
                        let t = format!("%cpct_{}_{}_t", name, txn.name);
                        writeln!(out, "  {} = trunc i8 {} to i1", t, cond.name).ok();
                        writeln!(out, "  {} = and i1 {}, true", r, t).ok();
                    } else {
                        writeln!(out, "  {} = icmp ne i64 {}, 0", r, cond.name).ok();
                    }
                    r
                };
                writeln!(
                    out,
                    "  br i1 {}, label %{}, label %{}",
                    cond_i1, fire_l, skip_l
                )
                .ok();
                writeln!(out, "{}:", fire_l).ok();

                for stmt in &txn.body {
                    let rewritten = Self::rewrite_cell_stmt_identifiers(stmt, name);
                    emit_statement(self, out, &rewritten, "  ");
                }

                writeln!(out, "  br label %{}", skip_l).ok();
                writeln!(out, "{}:", skip_l).ok();
            }
            // Phase 4: propagate cell-to-cell wires after convergence
            // Only propagate when the source cell is NOT threaded (threaded cells
            // store outputs to channel globals; propagation from those requires
            // a separate channel-read path in the main loop).
            let is_threaded = self.cell_thread_names.contains(name);
            if !is_threaded {
                for (from_cell, from_port, to_cell, to_param) in &self.ctx.cell_wires.clone() {
                    if from_cell != name {
                        continue;
                    }
                    let src_prefixed = format!("cell${}${}", from_cell, from_port);
                    let dst_prefixed = format!("cell${}${}", to_cell, to_param);
                    if let Some(&src_idx) = self.ctx.field_index_map.get(&src_prefixed) {
                        if let Some(&dst_idx) = self.ctx.field_index_map.get(&dst_prefixed) {
                            let src_ll_ty = &self.ctx.field_types[src_idx];
                            let dst_ll_ty = &self.ctx.field_types[dst_idx];
                            let src_gep =
                                format!("%cpw_src_{}_{}", self.fun.txn_counter, from_cell);
                            let dst_gep =
                                format!("%cpw_dst_{}_{}", self.fun.txn_counter, from_cell);
                            let src_val =
                                format!("%cpw_val_{}_{}", self.fun.txn_counter, from_cell);
                            self.fun.txn_counter += 1;
                            writeln!(
                                out,
                                "  {} = getelementptr %State, ptr %state, i32 0, i32 {}",
                                src_gep, src_idx
                            )
                            .ok();
                            writeln!(
                                out,
                                "  {} = getelementptr %State, ptr %state, i32 0, i32 {}",
                                dst_gep, dst_idx
                            )
                            .ok();
                            writeln!(
                                out,
                                "  {} = load {}, ptr {}, align 8",
                                src_val, src_ll_ty, src_gep
                            )
                            .ok();
                            writeln!(
                                out,
                                "  store {} {}, ptr {}, align 8",
                                dst_ll_ty, src_val, dst_gep
                            )
                            .ok();
                        }
                    }
                }
                // Sync cell output ports to parent trigger bindings
                for (trg_name, cell_name, port_name) in &self.ctx.cell_trigger_bindings.clone() {
                    if cell_name != name {
                        continue;
                    }
                    let src_key = format!("cell${}${}", cell_name, port_name);
                    let dst_key = trg_name.clone();
                    if let Some(&src_idx) = self.ctx.field_index_map.get(&src_key) {
                        if let Some(&dst_idx) = self.ctx.field_index_map.get(&dst_key) {
                            let src_ll_ty = &self.ctx.field_types[src_idx];
                            let dst_ll_ty = &self.ctx.field_types[dst_idx];
                            let src_gep =
                                format!("%cos_src_{}_{}", self.fun.txn_counter, cell_name);
                            let dst_gep =
                                format!("%cos_dst_{}_{}", self.fun.txn_counter, cell_name);
                            let src_val =
                                format!("%cos_val_{}_{}", self.fun.txn_counter, cell_name);
                            self.fun.txn_counter += 1;
                            writeln!(
                                out,
                                "  {} = getelementptr %State, ptr %state, i32 0, i32 {}",
                                src_gep, src_idx
                            )
                            .ok();
                            writeln!(
                                out,
                                "  {} = getelementptr %State, ptr %state, i32 0, i32 {}",
                                dst_gep, dst_idx
                            )
                            .ok();
                            writeln!(
                                out,
                                "  {} = load {}, ptr {}, align 8",
                                src_val, src_ll_ty, src_gep
                            )
                            .ok();
                            writeln!(
                                out,
                                "  store {} {}, ptr {}, align 8",
                                dst_ll_ty, src_val, dst_gep
                            )
                            .ok();
                        }
                    }
                }

                // Phase 4 (threaded): propagate wires from THREADED source cells.
                // Threaded cells store outputs to atomic channel globals. We read
                // those globals here and store the value into the target cell's
                // state slot. This runs after all cell convergence passes.
                for (from_cell, from_port, to_cell, to_param) in &self.ctx.cell_wires.clone() {
                    if !self.cell_thread_names.contains(from_cell) {
                        continue;
                    }
                    let dst_prefixed = format!("cell${}${}", to_cell, to_param);
                    if let Some(&dst_idx) = self.ctx.field_index_map.get(&dst_prefixed) {
                        let dst_ll_ty = &self.ctx.field_types[dst_idx];
                        let ch_val = format!("%ctw_val_{}_{}", self.fun.txn_counter, from_cell);
                        let ch_gep = format!("%ctw_ch_{}_{}", self.fun.txn_counter, from_cell);
                        let dst_gep = format!("%ctw_dst_{}_{}", self.fun.txn_counter, from_cell);
                        self.fun.txn_counter += 1;
                        // Volatile load from channel global
                        writeln!(
                            out,
                            "  {} = load volatile {}, ptr @chan_val_{}_{}, align 8",
                            ch_val, dst_ll_ty, from_cell, from_port
                        )
                        .ok();
                        writeln!(
                            out,
                            "  {} = getelementptr %State, ptr %state, i32 0, i32 {}",
                            dst_gep, dst_idx
                        )
                        .ok();
                        writeln!(
                            out,
                            "  store {} {}, ptr {}, align 8",
                            dst_ll_ty, ch_val, dst_gep
                        )
                        .ok();
                    }
                }
            }
        }

        self.fun.state_reg_name = prev_state;
        writeln!(out, "  ret void").ok();
        writeln!(out, "}}").ok();
        writeln!(out).ok();
    }

    /// Emit a thread function for a persistent cell that loops with nanosleep.
    /// The function takes a ptr to a %CellState struct, runs convergence,
    /// and stores outputs to atomic channel globals.
    pub(super) fn emit_cell_thread(&mut self, out: &mut String, cell: &crate::ast::CellDef) {
        let cell_name = &cell.name;
        // Thread function receives a private %CellState.<name>* allocated by the caller
        // in emit_main. We temporarily replace field_index_map and field_types with
        // the cell-local versions so all GEP loads/stores resolve against the
        // %CellState.<name> type instead of %State.
        let saved_imap = self.ctx.field_index_map.clone();
        let saved_types = self.ctx.field_types.clone();
        let saved_state_reg = self.fun.state_reg_name.clone();

        if let Some((cs_imap, cs_tys)) = self.ctx.cell_state_types.get(cell_name) {
            self.ctx.field_index_map = cs_imap.clone();
            self.ctx.field_types = cs_tys.clone();
        }
        writeln!(
            out,
            "define ptr @cell_thread_{}(ptr %state) local_unnamed_addr #0 {{",
            cell_name
        )
        .ok();
        writeln!(out, "  entry:").ok();
        self.fun.state_reg_name = "%state".to_string();

        let tick_ns = 1_000_000; // 1kHz default
        writeln!(out, "  %ts_sec = alloca i64, align 8").ok();
        writeln!(out, "  %ts_nsec = alloca i64, align 8").ok();
        writeln!(out, "  store i64 0, ptr %ts_sec").ok();
        writeln!(out, "  store i64 {}, ptr %ts_nsec", tick_ns).ok();

        writeln!(out, "  br label %loop").ok();
        writeln!(out, "loop:").ok();

        // nanosleep for tick interval
        writeln!(out, "  call i32 @nanosleep(ptr %ts_sec, ptr null)").ok();

        // Run convergence on cell state
        for txn in &cell.transactions {
            let pre = Self::rewrite_cell_identifiers(&txn.contract.pre_condition, cell_name);
            let cond = self.emit_expr(out, &pre, "  ");
            let fire_l = format!(".ct_{}_{}", cell_name, txn.name);
            let skip_l = format!(".ct_{}_{}_s", cell_name, txn.name);
            let cond_i1 = {
                let r = format!("%cti_{}_{}", cell_name, txn.name);
                self.fun.txn_counter += 1;
                if cond.ty == Type::bool_() {
                    writeln!(out, "  {} = and i1 {}, true", r, cond.name).ok();
                } else {
                    writeln!(out, "  {} = icmp ne i64 {}, 0", r, cond.name).ok();
                }
                r
            };
            writeln!(
                out,
                "  br i1 {}, label %{}, label %{}",
                cond_i1, fire_l, skip_l
            )
            .ok();
            writeln!(out, "{}:", fire_l).ok();
            for stmt in &txn.body {
                let rewritten = Self::rewrite_cell_stmt_identifiers(stmt, cell_name);
                emit_statement(self, out, &rewritten, "  ");
            }
            writeln!(out, "  br label %{}", skip_l).ok();
            writeln!(out, "{}:", skip_l).ok();
        }

        // Atomic store outputs to channel globals
        // Use %CellState.<name> type for GEPs since cell fields are in the cell state
        let cell_state_type = format!("%CellState.{}", cell_name);
        let output_names = Self::extract_output_names_llvm(&cell.output_type);
        for port_name in &output_names {
            let prefixed = format!("cell${}${}", cell_name, port_name);
            if let Some(&idx) = self.ctx.field_index_map.get(&prefixed) {
                let ll_ty = &self.ctx.field_types[idx];
                let gep = format!("%ctg_{}_{}", cell_name, port_name);
                writeln!(
                    out,
                    "  {} = getelementptr {}, ptr {}, i32 0, i32 {}",
                    gep, cell_state_type, self.fun.state_reg_name, idx
                )
                .ok();
                let val = format!("%ctv_{}_{}", cell_name, port_name);
                writeln!(out, "  {} = load {}, ptr {}, align 8", val, ll_ty, gep).ok();
                writeln!(
                    out,
                    "  store atomic {} {}, ptr @chan_val_{}_{} seq_cst, align 8",
                    ll_ty, val, cell_name, port_name
                )
                .ok();
            }
        }
        // Set dirty flag
        writeln!(
            out,
            "  store atomic i8 1, ptr @chan_dirty_{} seq_cst, align 1",
            cell_name
        )
        .ok();

        self.fun.state_reg_name = saved_state_reg;
        self.ctx.field_index_map = saved_imap;
        self.ctx.field_types = saved_types;
        writeln!(out, "  br label %loop").ok();
        writeln!(out, "}}").ok();
        writeln!(out).ok();
    }

    /// Emit channel globals for a persistent cell's output ports.
    pub(super) fn emit_cell_channel_globals(
        &mut self,
        out: &mut String,
        cell: &crate::ast::CellDef,
    ) {
        let cell_name = &cell.name;
        let output_names = Self::extract_output_names_llvm(&cell.output_type);
        // For persistent cells, look up field types in cell_state_types
        if let Some((cs_imap, cs_tys)) = self.ctx.cell_state_types.get(cell_name) {
            for port_name in &output_names {
                let prefixed = format!("cell${}${}", cell_name, port_name);
                if let Some(&idx) = cs_imap.get(&prefixed) {
                    let ll_ty = &cs_tys[idx];
                    let init = if ll_ty.contains('*') { "null" } else { "0" };
                    writeln!(
                        out,
                        "@chan_val_{}_{} = global {} {}, align 8",
                        cell_name, port_name, ll_ty, init
                    )
                    .ok();
                }
            }
        } else {
            // Fall back to field_index_map for non-persistent cells (shouldn't happen)
            for port_name in &output_names {
                let prefixed = format!("cell${}${}", cell_name, port_name);
                if let Some(&idx) = self.ctx.field_index_map.get(&prefixed) {
                    let ll_ty = &self.ctx.field_types[idx];
                    let init = if ll_ty.contains('*') { "null" } else { "0" };
                    writeln!(
                        out,
                        "@chan_val_{}_{} = global {} {}, align 8",
                        cell_name, port_name, ll_ty, init
                    )
                    .ok();
                }
            }
        }
        writeln!(out, "@chan_dirty_{} = global i8 0, align 1", cell_name).ok();
    }

    // ── AsmFn Emission ──────────────────────────────────────────────

    /// 2026-07-29: Emit an LLVM function from an AsmFn declaration.
    /// Each instruction in the body becomes a `call asm sideeffect` call.
    /// The function signature matches the declared params and return type.
    /// Registers are allocated by LLVM's register allocator (use "=r"/"r" constraints).
    pub(super) fn emit_asm_fn(&mut self, out: &mut String, af: &crate::ast::AsmFn) {
        // Determine LLVM return type
        let ll_ret = self.llvm_type(&af.ret_type);
        let ll_name = &af.name;

        // Emit the function header
        writeln!(out, "define {} @{}(", ll_ret, ll_name).ok();
        for (i, (_, t)) in af.params.iter().enumerate() {
            if i > 0 {
                write!(out, ", ").ok();
            }
            write!(out, "{} %arg{}", self.llvm_type(t), i).ok();
        }
        writeln!(out, ") local_unnamed_addr #8 {{").ok();
        writeln!(out, "  entry:").ok();

        if af.body.is_empty() {
            // No instructions — return 0
            writeln!(out, "  ret {} 0", ll_ret).ok();
            writeln!(out, "}}").ok();
            return;
        }

        // Build constraint string and operand list for each instruction.
        // Each instruction uses "=r" for result and "r" for each param.
        let num_operands = af.params.len();
        let result_operand = if af.ret_type != crate::ast::Type::Void {
            1
        } else {
            0
        };

        for (ins_idx, instruction) in af.body.iter().enumerate() {
            // Substitute {param} → $N and {result} → $0
            let mut asm_text = instruction.clone();
            // Replace {result} with $0 (output operand)
            if result_operand > 0 {
                asm_text = asm_text.replace("{result}", "$0");
            }
            // Replace {param_name} with $N+1 (input operand)
            let mut offset = result_operand;
            for (p_idx, (p_name, _)) in af.params.iter().enumerate() {
                let placeholder = format!("{{{}}}", p_name);
                asm_text = asm_text.replace(&placeholder, &format!("${}", offset));
                offset += 1;
            }

            let is_last = ins_idx == af.body.len() - 1;

            if result_operand > 0 {
                // Build constraint: "=r" for output, "r" for each input, then clobbers
                let mut constraint = "=r".to_string();
                for _ in &af.params {
                    constraint.push_str(",r");
                }
                if !af.params.is_empty() {
                    constraint.push(',');
                }
                constraint.push_str("~{dirflag},~{fpsr},~{flags}");

                let mut args = Vec::new();
                for (_, t) in &af.params {
                    args.push(format!("{} %arg{}", self.llvm_type(t), args.len()));
                }

                writeln!(
                    out,
                    "  %r{} = call {} asm \"{}\", \"{}\"({})",
                    ins_idx,
                    ll_ret,
                    asm_text,
                    constraint,
                    args.join(", ")
                )
                .ok();

                if is_last {
                    writeln!(out, "  ret {} %r{}", ll_ret, ins_idx).ok();
                }
            } else {
                // No return value (void function or intermediate)
                let mut constr = String::new();
                for (i, (_, _)) in af.params.iter().enumerate() {
                    if i > 0 {
                        constr.push(',');
                    }
                    constr.push('r');
                }
                if !af.params.is_empty() {
                    constr.push(',');
                }
                constr.push_str("~{dirflag},~{fpsr},~{flags}");
                let args: Vec<String> = af
                    .params
                    .iter()
                    .enumerate()
                    .map(|(i, (_, t))| format!("{} %arg{}", self.llvm_type(t), i))
                    .collect();
                writeln!(
                    out,
                    "  call void asm sideeffect \"{}\", \"{}\"({})",
                    asm_text,
                    constr,
                    args.join(", ")
                )
                .ok();
            }
        }

        // Close function if no ret was emitted
        if result_operand == 0 || af.body.len() > 1 {
            writeln!(out, "  ret {} 0", ll_ret).ok();
        }
        writeln!(out, "}}").ok();
    }

    /// 2026-09-21: Emit an LLVM `declare` for a `bad fn` — the body is
    /// compiled through the bad backend and linked as an .o file.
    pub(super) fn emit_bad_fn_declare(&mut self, out: &mut String, bf: &crate::ast::top::BadFn) {
        let ll_ret = self.llvm_type(&bf.ret_type);
        write!(out, "declare {} @{}(", ll_ret, bf.name).ok();
        // 2026-09-23 (stateless-defn mechanism): the bad ABI passes the
        // implicit `%state` pointer as the FIRST ABI arg (bad_param_env
        // starts .bv-called fns at register index 1). The declare must match
        // the .o the bad backend emits — a stateless caller passing %state
        // to a `declare @boot_putc(i64)` was a param-count mismatch
        // (opt: "use of undefined value '%state'"). Gate on defn_takes_state
        // so a genuinely stateless bad fn (no state) stays 1-arg.
        let st = if self.ctx.defn_takes_state(&bf.name) {
            "ptr"
        } else {
            ""
        };
        let mut first = st.is_empty();
        if !st.is_empty() {
            write!(out, "ptr").ok();
        }
        for (_, t) in bf.params.iter() {
            if first {
                first = false;
                write!(out, "{}", self.llvm_type(t)).ok();
            } else {
                write!(out, ", {}", self.llvm_type(t)).ok();
            }
        }
        writeln!(out, ") #6").ok();
    }

    // ── ISR handlers + vector tables (2026-09-06, ISR plan) ────────────
    //
    // The MECHANISM (explicit in `<>`, else the profile's isr_mechanism —
    // ctx.isr_mechanism) owns the calling convention and table layout; the
    // compiler owns the emission. Body shape:
    //
    //   define void @<name>() nounwind ["interrupt"="IRQ"] {
    //     call void @__isr_body_<name>();
    //     ret void
    //   }
    //
    // The interrupt attribute (or x86_intrcc) makes LLVM emit the
    // mechanism's prologue/epilogue around the CALL — the body itself is
    // an ordinary function emitted through emit_definition (one statement
    // pipeline, DRY; the call layer optimizes away under -O3).

    /// Resolve the ISR's mechanism from the declaration or the profile.
    fn isr_resolve_mechanism(
        &self,
        isr: &crate::ast::top::IsrHandler,
    ) -> Result<(String, crate::target::IsrMechanism), String> {
        let registry = crate::target::IsrMechanismConfig::load();
        let name = isr
            .mechanism
            .as_deref()
            .or(self.ctx.isr_mechanism.as_deref());
        let Some(name) = name else {
            return Err(format!(
                "isr '{}': no ISR mechanism — the typecheck should have \
                 rejected this; declare isr<mechanism> or set isr_mechanism \
                 in the target profile",
                isr.name
            ));
        };
        registry
            .get(name)
            .cloned()
            .map(|m| (name.to_string(), m))
            .ok_or_else(|| {
                format!(
                    "isr '{}': mechanism '{}' is not a row of \
                 config/isr-targets.dbvl",
                    isr.name, name
                )
            })
    }

    /// Resolve the ISR's vector slot — literal index or board-file name.
    pub(crate) fn isr_resolve_slot(
        &self,
        isr: &crate::ast::top::IsrHandler,
    ) -> Result<u64, String> {
        match &isr.vector {
            crate::ast::Expr::Decimal(n) => Ok(*n as u64),
            crate::ast::Expr::Identifier(name) => crate::address_resolver::resolve_isr_vector(name)
                .ok_or_else(|| {
                    format!(
                        "isr '{}': vector name '{}' has no row in the active \
                         board's interrupts.dbvl",
                        isr.name, name
                    )
                }),
            _ => Err(format!(
                "isr '{}': vector must be a literal or a board-file name",
                isr.name
            )),
        }
    }

    /// Emit one ISR handler: body function + interrupt-convention wrapper.
    pub(crate) fn emit_isr_handler(
        &mut self,
        out: &mut String,
        isr: &crate::ast::top::IsrHandler,
    ) -> Result<(), String> {
        let (mech_name, mech) = self.isr_resolve_mechanism(isr)?;
        let _ = mech_name;
        let body_name = format!("__isr_body_{}", isr.name);

        // The body as an ordinary definition — one statement pipeline.
        // Void return: an ISR never returns a value; without an explicit
        // output_type the defn emitter would default the ret type.
        let body_defn = crate::ast::top::Definition {
            name: body_name.clone(),
            type_params: vec![],
            parameters: isr.params.clone(),
            output_type: Some(crate::ast::top::OutputType::Single(crate::ast::Type::Void)),
            outputs: vec![],
            contract: isr.contract.clone(),
            body: isr.body.clone(),
            metadata: Default::default(),
            derivation: None,
            modifiers: vec![],
            annotations: vec![],
            variadic_param: None,
            span: Some(isr.span.clone()),
            doc: Some(format!(
                "ISR body for {} (plan 2026-09-06-isr-handlers-and-sections.md)",
                isr.name
            )),
        };
        // needs_state=true — the body shares the program state (the global
        // when ISR handlers exist; the wrapper passes it explicitly).
        // 2026-11-12 (H5 phase A): ISR bodies are synthetic (no top-level
        // HIR callable) — no HIR body, AST emission as before.
        self.emit_definition(
            out,
            DefinitionEmitSpec {
                definition: &body_defn,
                needs_state: self.ctx.state_is_global,
                hir_body: None,
                hir_facts_aligned: false,
            },
        );
        writeln!(out).ok();

        // The interrupt wrapper — mechanism calling convention inline.
        let _ = mech_name;
        // 2026-09-14 (machine-entry plan): `full_context` mechanisms get the
        // PREEMPTIVE-SERVICE scaffold instead of the partial-save attribute:
        // save x1–x31 + sp into @__briev_trap_frame (via tp exchanged with
        // mscratch — tp is free: no TLS in generated code), swap to the
        // kernel stack (frame slot 31), run the typed body, restore, `mret`.
        // mscratch must hold the frame base before the first trap — the
        // program's bootstrap/shim initializes it (documented protocol).
        if mech.full_context && mech.convention == crate::target::IsrConv::RiscvInterrupt {
            if !self.trap_frame_emitted {
                writeln!(
                    out,
                    "@__briev_trap_frame = global [32 x i64] zeroinitializer"
                )
                .ok();
                self.trap_frame_emitted = true;
            }
            let mut saves = String::new();
            let mut loads = String::new();
            for reg in 1..=31u32 {
                let off = (reg - 1) * 8;
                saves.push_str(&format!("sd x{}, {}(tp); ", reg, off));
                loads.push_str(&format!("ld x{}, {}(tp); ", reg, off));
            }
            let scaffold = format!(
                "csrrw tp, mscratch, tp; {}ld sp, 248(tp); \
                 la a0, __briev_state; call {}; \
                 {}csrrw tp, mscratch, tp; mret",
                saves, body_name, loads
            );
            writeln!(out, "define void @{}() naked noinline align 4 {{", isr.name).ok();
            writeln!(out, "entry:").ok();
            writeln!(
                out,
                "  call void asm sideeffect \"{}\", \"~{{memory}}\"()",
                scaffold
            )
            .ok();
            writeln!(out, "  unreachable").ok();
            writeln!(out, "}}").ok();
            return Ok(());
        }
        let define_line = match mech.convention {
            crate::target::IsrConv::X86Intr => {
                format!("define x86_intrcc void @{}() nounwind {{", isr.name)
            }
            // 2026-09-13 (Phase 3, rv64): align 4 — mtvec's base field
            // requires 4-byte alignment; RVC allows 2-byte function
            // alignment, which lands the wrapper at mtvec-reserved bits
            // (mode field) — traps then vector to mid-instruction garbage.
            crate::target::IsrConv::RiscvInterrupt => format!(
                "define void @{}() nounwind \"interrupt\"=\"machine\" align 4 {{",
                isr.name
            ),
            crate::target::IsrConv::ArmIrq => format!(
                "define void @{}() nounwind \"interrupt\"=\"IRQ\" {{",
                isr.name
            ),
        };
        writeln!(out, "{}", define_line).ok();
        writeln!(out, "entry:").ok();
        if self.ctx.state_is_global {
            writeln!(out, "  call void @{}(ptr @__briev_state)", body_name).ok();
        } else {
            writeln!(out, "  call void @{}()", body_name).ok();
        }
        writeln!(out, "  ret void").ok();
        writeln!(out, "}}").ok();
        Ok(())
    }

    /// Emit the vector table(s) + default handlers — one table per
    /// mechanism group, after all handler definitions. Layout per the
    /// mechanism row: entry stride, optional SP slot 0, thumb bit.
    pub(crate) fn emit_isr_vector_tables(&mut self, out: &mut String, items: &[TopLevel]) {
        let isr_items: Vec<&crate::ast::top::IsrHandler> = items
            .iter()
            .filter_map(|i| match i {
                TopLevel::IsrHandler(h) => Some(h),
                _ => None,
            })
            .collect();
        if isr_items.is_empty() {
            return;
        }
        // Group by resolved mechanism (sorted for deterministic emission).
        let mut groups: std::collections::BTreeMap<
            String,
            Vec<(&crate::ast::top::IsrHandler, u64)>,
        > = Default::default();
        for isr in &isr_items {
            let Ok((mech_name, _)) = self.isr_resolve_mechanism(isr) else {
                continue;
            };
            let Ok(slot) = self.isr_resolve_slot(isr) else {
                continue;
            };
            groups.entry(mech_name).or_default().push((isr, slot));
        }
        let registry = crate::target::IsrMechanismConfig::load();
        for (mech_name, mut handlers) in groups {
            let Some(mech) = registry.get(&mech_name) else {
                continue;
            };
            // SP slot (ARM): slot 0 is the initial stack pointer — the
            // startup code sets the real value; the table reserves the
            // slot with 0.
            let sp_pad = if mech.sp_slot { 1 } else { 0 };
            handlers.sort_by_key(|(_, slot)| *slot);
            let max_slot = handlers.iter().map(|(_, s)| *s).max().unwrap_or(0);
            let table_len = max_slot + 1 + sp_pad;
            let word = if mech.entry_stride == 4 { "i32" } else { "i64" };

            // Default handler — one spin-loop definition per group, emitted
            // only when at least one slot is undeclared.
            let has_gaps = (0..table_len).any(|s| {
                let effective = if mech.sp_slot && s == 0 { u64::MAX } else { s };
                !handlers.iter().any(|(_, slot)| *slot == effective) && !(mech.sp_slot && s == 0)
            });
            let default_name = mech.default_handler.clone();
            if has_gaps {
                // Entry block must have no predecessors — branch into the
                // spin label rather than looping on the entry itself.
                writeln!(out, "define void @{}() nounwind {{", default_name).ok();
                writeln!(out, "entry:").ok();
                writeln!(out, "  br label %spin_{}", default_name).ok();
                writeln!(out, "spin_{}:", default_name).ok();
                writeln!(out, "  br label %spin_{}", default_name).ok();
                writeln!(out, "}}").ok();
                writeln!(out).ok();
            }

            // The table itself.
            let entries: Vec<String> = (0..table_len)
                .map(|s| {
                    if mech.sp_slot && s == 0 {
                        return format!("{} 0", word);
                    }
                    let handler = handlers
                        .iter()
                        .find(|(_, slot)| *slot == s)
                        .map(|(h, _)| h.name.clone())
                        .unwrap_or_else(|| default_name.clone());
                    // Plain ptrtoint constexpr — the linker applies the ISA bit
                    // (Thumb) via the symbol relocation (R_ARM_ABS32 sets bit 0
                    // for Thumb symbols); LLVM 18 rejects `or` constexprs in
                    // globals, and faking the bit in IR would fight the linker.
                    format!("{} ptrtoint (ptr @{} to {})", word, handler, word)
                })
                .collect();
            let section = if mech.table_section.is_empty() {
                String::new()
            } else {
                format!(", section \"{}\"", mech.table_section)
            };
            writeln!(
                out,
                "@__vector_table_{} = global [{} x {}] [ {} ]{}, align {}",
                mech_name,
                table_len,
                word,
                entries.join(", "),
                section,
                mech.entry_stride
            )
            .ok();
            writeln!(out).ok();
        }
    }
}

// ═══ 2026-08-26 (async Phase C, plan 2026-08-26-async-phase-c-segmented-
//     lowering.md): compiled task concurrency — segmented continuations ═══
//
// A spawned defn lowers to N segment functions `__task_<fn>_seg<k>` over a
// shared argv block (params only — locals die at yield, the probed reference
// rule), plus a private fn-pointer table. Spawn/await/event reads call the
// PURE-BRIEV scheduler twins in lib/std/cast_lanes.bv (briev_task_spawn_impl
// / briev_await_impl / briev_event_*_impl) over the backend-owned
// @__briev_sched / @__briev_events head globals, dispatched via TaskCall# —
// the round-robin is exactly the interpreter's Await handler.
//
// 2026-09-28 (Family H cleanup): the old C-symbol declares here
// (briev_task_spawn/await/cancel + briev_event_*) were deleted with the C
// task/event machine in briev_rt.c — no emitted IR references them.
//
// TEMP undo: delete this block + the Await/spawn/FreeHint arms to return to
// eager-inline spawns.

impl crate::backend::llvm::LlvmBackend {
    /// Emit everything the segmented task runtime needs: per-task segment
    /// functions and the segment-table globals.
    pub(super) fn emit_task_runtime(&mut self, out: &mut String) {
        let mut names: Vec<String> = self.ctx.task_segments.keys().cloned().collect();
        names.sort();
        for name in &names {
            let (segments, params): (Vec<Vec<Statement>>, Vec<(String, Type)>) =
                self.ctx.task_segments.get(name).unwrap().clone();
            let nseg = segments.len();
            // Segment functions first, then the table referencing them.
            for (k, seg) in segments.iter().enumerate() {
                let is_last = k + 1 == nseg;
                self.emit_task_segment_fn(out, name, k, seg, &params, is_last);
                writeln!(out).ok();
            }
            let seg_names: Vec<String> = (0..nseg)
                .map(|k| format!("ptr @__task_{name}_seg{k}"))
                .collect();
            writeln!(
                out,
                "@__task_{name}_segments = private constant [{} x ptr] [{}]",
                nseg,
                seg_names.join(", ")
            )
            .ok();
            writeln!(out).ok();
        }
    }

    /// One segment function: `define {i64,i32} @__task_<fn>_seg<k>(ptr %argv)`.
    /// Params load from the argv block as i64 slots — the SAME representation
    /// defn parameters carry after entry adaptation (Ptr arrives as an i64
    /// address; boxed scalars as i64). Only the FINAL segment (or a
    /// `term expr;`) reports finished=1.
    fn emit_task_segment_fn(
        &mut self,
        out: &mut String,
        task_name: &str,
        k: usize,
        body: &[Statement],
        params: &[(String, Type)],
        is_last: bool,
    ) {
        self.fun.pending_cleanup.clear();
        self.fun.clear_locals();
        self.fun.reassigned_lets.clear();
        self.fun.expr_dedup_cache.clear();
        self.fun.is_static_bound = false;
        self.fun.ssa_old_int_regs.clear();
        self.fun.ssa_old_float_regs.clear();
        self.fun.fn_ret_ty = "i64".to_string();
        self.fun.returns_i64 = true;
        self.fun.terminated = false;
        self.fun.is_task_segment = true;
        // 2026-09-10 (task machine migration): C-flat ABI - the machine is
        // a Briev defn dispatching through TaskCall# (i64 status return);
        // the segment stores its value into the caller's out cell. %state
        // is threaded because segment bodies call state-taking defns.
        writeln!(
            out,
            "define internal i64 @__task_{task_name}_seg{k}({}, ptr %argv, ptr %out) {{",
            self.ctx.state_ptr_param
        )
        .ok();
        writeln!(out, "entry:").ok();
        for (i, (pname, pty)) in params.iter().enumerate() {
            let slot = self.fun.gen_reg();
            writeln!(
                out,
                "  {slot} = getelementptr inbounds [8 x i64], ptr %argv, i32 0, i32 {i}"
            )
            .ok();
            let val = self.fun.gen_reg();
            writeln!(out, "  {val} = load i64, ptr {slot}").ok();
            // 2026-11-28 (wasm32 width-channel completion, RC1): the argv slot
            // is an i64 WORD but the bound param's SSA form must be the
            // declared width — an Int param is i32 on wasm32. Record the
            // emitted width so the next consumer adapts (trunc) instead of
            // emitting `mul i32 <i64>` (spawn_await_segments, spsc_smoke).
            self.fun.record_value_width(&val, BOXED_WORD);
            // Real declared types — Phase D arms dispatch on Event(_) here;
            // Int-typed wires and scalars share the i64 representation, so
            // the LOAD stays uniform either way.
            self.fun.let_bindings.insert(pname.clone(), val);
            self.fun
                .let_original_types
                .insert(pname.clone(), pty.clone());
            self.fun
                .let_binding_types
                .insert(pname.clone(), pty.clone());
        }
        let mut last_val: Option<String> = None;
        // 2026-08-27 fix: `term expr;` is intercepted BEFORE the generic
        // statement emitter — its defn-style `ret i64` would both bypass this
        // function's {i64,i32} ABI and strand dead code. Bare `term;` is a
        // convergence checkpoint (interpreter: Ok(Void), continue).
        let mut saw_term = false;
        for s in body {
            if self.fun.terminated {
                break;
            }
            match s {
                Statement::Term(Some(e)) => {
                    let reg = self.emit_expr(out, e, "  ");
                    let val = self.adapt_to_i64(out, "  ", &reg);
                    last_val = Some(val);
                    saw_term = true;
                    break;
                }
                Statement::Term(None) => {}
                other => {
                    let reg =
                        crate::backend::llvm::emit_stmt::emit_statement(self, out, other, "  ");
                    if self.llvm_type(&reg.ty) == "i64" {
                        last_val = Some(reg.name.clone());
                    } else {
                        last_val = Some(self.adapt_to_i64(out, "  ", &reg));
                    }
                }
            }
        }
        let value_reg = match last_val {
            Some(v) => v,
            None => {
                let z = self.fun.gen_reg();
                writeln!(out, "  {z} = add i64 0, 0").ok();
                z
            }
        };
        let finished: i32 = if is_last || saw_term || self.fun.terminated {
            1
        } else {
            0
        };
        let outv = self.fun.gen_reg();
        writeln!(out, "  {outv} = getelementptr i64, ptr %out, i64 0").ok();
        writeln!(out, "  store i64 {value_reg}, ptr {outv}").ok();
        let outs = self.fun.gen_reg();
        writeln!(out, "  {outs} = getelementptr i64, ptr %out, i64 1").ok();
        writeln!(out, "  store i64 {finished}, ptr {outs}").ok();
        writeln!(out, "  ret i64 {finished}").ok();
        writeln!(out, "}}").ok();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Parse real Briev source into top-level items (behavioral tests —
    /// AGENTS "test the contract, not the implementation"). Same helper
    /// shape as the other analysis-pass test modules (defn_liveness,
    /// export_abi).
    fn parse(src: &str) -> Vec<TopLevel> {
        let tokens = crate::lexer::tokenize(src).expect("tokenize");
        let mut parser = crate::parser::Parser::new(tokens, src);
        parser.parse_program().expect("parse")
    }

    #[test]
    fn void_defn_call_site_binds_no_result() {
        // 2026-10-15 (`-> Void` callees): a defn declared `-> Void` registers
        // its return type as `[Void]` (OutputType::Single(Void) → all_types()),
        // not `[]`. `callee_declares_void` must recognize BOTH forms, else the
        // call site names the void result — `%tN = call void @bump()`, which
        // clang rejects ("instructions returning void cannot have a name").
        // The discriminator is the `= call void` binding: the buggy emitter
        // contains it, the fixed one only a bare `call void`.
        let src = r#"
            defn bump() -> Void { Store#(8, 7, 1); };
            node entry [beginprogram][true] {
                bump();
                endprogram Print#(7);
            };
        "#;
        let program = parse(src);
        let mut backend = LlvmBackend::new();
        let ir = backend.generate(&program, None);
        assert!(
            ir.contains("define void @bump"),
            "the `-> Void` defn must be emitted: {ir}"
        );
        assert!(
            ir.contains("call void @bump()"),
            "the call site must emit a plain void call: {ir}"
        );
        assert!(
            !ir.contains("= call void @bump()"),
            "a void result must not be bound to a register name: {ir}"
        );
    }

    /// 2026-10-16 (term-semantics plan §1): a bare `term;` in a defn with a
    /// real postcondition emits a conditional stop — the met block branches
    /// to the exit, the cont block carries the rest of the body.
    #[test]
    fn bare_term_in_defn_is_p_gated() {
        // The defn must be CALLED from a live node or liveness drops it
        // (dead defns are never emitted — see src/analysis/defn_liveness.rs).
        let src = r#"
            defn f(x: Int) -> Void [true][x > 0] {
                when x > 5 { term; };
            };
            node entry [beginprogram][true] {
                f(3);
                endprogram Print#(1);
            };
        "#;
        let program = parse(src);
        let mut backend = LlvmBackend::new();
        let ir = backend.generate(&program, None);
        assert!(ir.contains("define void @f"), "called defn emitted: {ir}");
        assert!(ir.contains("term.met"), "P-gated stop block: {ir}");
        assert!(ir.contains("term.cont"), "unmet path continues: {ir}");
        assert!(ir.contains("br i1"), "P evaluated as a branch: {ir}");
    }

    /// A bare `term;` with NO postcondition is an unconditional stop.
    #[test]
    fn bare_term_without_post_stops_unconditionally() {
        let src = r#"
            defn g() -> Void {
                term;
                Store#(8, 7, 1);
            };
            node entry [beginprogram][true] {
                g();
                endprogram Print#(1);
            };
        "#;
        let program = parse(src);
        let mut backend = LlvmBackend::new();
        let ir = backend.generate(&program, None);
        assert!(ir.contains("define void @g"), "called defn emitted: {ir}");
        assert!(!ir.contains("term.met"), "no P — no conditional stop: {ir}");
    }

    /// A reactive node's bare `term;` P-gates against the node's
    /// postcondition (met → the abort/next-txn label, unmet → continue).
    #[test]
    fn bare_term_in_node_is_p_gated() {
        let src = r#"
            let n: Int = 0;
            node main [n == 0][n == 1] {
                when n == 0 { term; };
                n = 1;
                endprogram;
            };
        "#;
        let program = parse(src);
        let mut backend = LlvmBackend::new();
        let ir = backend.generate(&program, None);
        assert!(ir.contains("term.met"), "node bare term P-gated: {ir}");
        assert!(ir.contains("term.cont"), "unmet path continues: {ir}");
    }

    #[test]
    fn coerce_to_i8_bool_normalizes_wide_registers() {
        // 2026-10-15 (bool-width canonicalization): the helper must convert
        // a wide register to the canonical i8 Bool (invariant I1) — the
        // And/Or arms used to emit at the operand's width under a bool
        // label, the desync that produced `or i64` feeding `trunc i8`.
        let mut backend = LlvmBackend::new();
        let mut out = String::new();
        let wide = TypedRegister {
            name: "%wide".to_string(),
            ty: Type::int(),
        };
        let coerced = backend.coerce_to_i8_bool(&mut out, "  ", &wide);
        assert_eq!(
            coerced.ty,
            Type::bool_(),
            "result must carry the bool label"
        );
        assert!(
            out.contains("trunc i64 %wide to i8"),
            "an i64-labeled operand must be truncated to the canonical i8: {out}"
        );

        let mut out2 = String::new();
        let canonical = TypedRegister {
            name: "%b".to_string(),
            ty: Type::bool_(),
        };
        let same = backend.coerce_to_i8_bool(&mut out2, "  ", &canonical);
        assert!(
            out2.is_empty(),
            "a canonical bool passes through without new IR: {out2}"
        );
        assert_eq!(same.name, "%b");
    }

    #[test]
    fn result_gate_or_emits_canonical_i8() {
        // 2026-10-15 (bool-width canonicalization): the callable-txn
        // convergence gate `[yes(term) || no(term)]` must retain canonical i8
        // Bool values — the desync class produced `or i64` feeding the
        // gate's `trunc i8`, which clang rejects ("defined with type 'i64'
        // but expected 'i8'"). 2026-10-22: lazy logical lowering now merges
        // edges instead of combining eager registers; preserve the width
        // invariant without pinning the retired register-only instruction.
        let src = r#"
            defn yes(x: Int) -> Bool { term true; };
            defn no(x: Int) -> Bool { term false; };
            txn step(k: Int)
                [k >= 0][yes(term) || no(term)] -> Int {
                term k;
            };
            let n: Int = 0;
            node main [n == 0][n == 1] {
                let r: Int = step(3);
                endprogram Print#(r);
            };
        "#;
        let program = parse(src);
        let mut backend = LlvmBackend::new();
        let ir = backend.generate(&program, None);
        assert!(
            ir.contains("phi i8"),
            "the gate disjunction merges at the canonical width: {ir}"
        );
        assert!(
            !ir.contains("= or i64"),
            "no i64 disjunction may feed a bool-labeled gate: {ir}"
        );
        assert!(
            ir.contains("%pc"),
            "the convergence gate must be emitted (guards the vacuous pass \
             where the txn folds away entirely)"
        );
    }

    #[test]
    fn defn_wrapping_malloc_is_not_memory_read() {
        // 2026-10-19 (fix: Malloc# omitted from definition_touches_raw_memory's
        // RAW list): a defn whose only raw-memory op is Malloc# was judged
        // side-effect-free and emitted memory(read) (#8). Under -O3 LTO, LLVM
        // then CSE'd two identical-argument calls into ONE allocation, so two
        // `alloc(n)` calls returned the SAME pointer — aliasing and a later
        // double-free. The defn must instead get memory(readwrite) (#13) so the
        // allocations stay distinct.
        //
        // Behavioral assertion (contract, not implementation): the emitted
        // @alloc_box function must NOT carry a memory(read) attribute group
        // body; it must be memory(readwrite). We check the attribute text
        // rather than the specific #N index (the index is an implementation
        // detail; the memory effect is the contract).
        let src = r#"
            defn alloc_box(n: Int) -> Int {
                let a: Int = Malloc#(n * 8) as Int;
                term a;
            };
            node entry [beginprogram][true] {
                let x: Int = alloc_box(2);
                let y: Int = alloc_box(2);
                endprogram Print#(x - y);
            };
        "#;
        let program = parse(src);
        let mut backend = LlvmBackend::new();
        let ir = backend.generate(&program, None);
        assert!(
            ir.contains("@alloc_box"),
            "the Malloc#-wrapping defn must be emitted: {ir}"
        );
        // The original regression selected #13 instead of read-only #8.
        // 2026-11-04: ownership lowering may clone groups to update effects;
        // check the resulting memory contract, not the historical group ID.
        assert!(
            super::super::reclamation::permits_raw_memory(&ir, "@alloc_box"),
            "an allocating function must permit unrestricted memory effects: {ir}"
        );
    }
    #[test]
    fn defn_indexing_raw_ptr_is_memory_readwrite() {
        // A defn whose only memory operation is `p[i] = 1` must carry #13
        // (memory(readwrite)). Emitting #8 tells LTO it only touches memory
        // through pointer arguments, but the access goes through an inttoptr'd
        // i64 address; a sibling load can then be hoisted across the store.
        let src = r#"
            defn store_pick(p: Ptr<Int>, i: Int) {
                p[i] = 1;
            };
            defn load_pick(p: Ptr<Int>, i: Int) -> Int {
                term p[i];
            };
            node entry [beginprogram][true] {
                let p: Ptr<Int> = Malloc#(16) as Ptr<Int>;
                store_pick(p, 0);
                endprogram load_pick(p, 0);
            };
        "#;
        let program = parse(src);
        let mut backend = LlvmBackend::new();
        let ir = backend.generate(&program, None);
        for name in ["@store_pick", "@load_pick"] {
            assert!(
                super::super::reclamation::permits_raw_memory(&ir, name),
                "raw address access must permit unrestricted memory effects: {name}"
            );
        }
    }
}

/// 2026-10-20 (BUGS.md "string concat miscompiles at -O2"): free-function
/// seam over the associated `LlvmBackend::definition_touches_raw_memory`, so
/// the transitive-closure computation in `llvm::mod` can consult it without
/// naming the backend type (private to this module).
pub(crate) fn definition_touches_raw_memory_fn(stmts: &[Statement]) -> bool {
    LlvmBackend::definition_touches_raw_memory(stmts)
}

/// 2026-12-04 (issue #194 regression): collect every `let name: T` declared
/// in `body` (recursing into every body-carrying statement form) into a
/// name → declared-type map. Used to gate which projected assignments need a
/// pre-declared entry slot.
fn collect_declared_let_types(
    body: &[Statement],
    out: &mut std::collections::HashMap<String, Option<Type>>,
) {
    for s in body {
        match s {
            Statement::Let { name, ty, .. } => {
                out.insert(name.clone(), ty.clone());
            }
            Statement::Guarded(_, inner)
            | Statement::Block(inner)
            | Statement::SyncBlock(inner)
            | Statement::Defer(inner)
            | Statement::Mutex(inner) => collect_declared_let_types(inner, out),
            Statement::Foreach { body: inner, .. } => collect_declared_let_types(inner, out),
            Statement::Match { arms, .. } => {
                for arm in arms {
                    collect_declared_let_types(&arm.body, out);
                }
            }
            _ => {}
        }
    }
}

/// 2026-12-04 (issue #194 regression): collect the base identifiers of every
/// PROJECTION assignment (`o.x = …`, `o.a[0] = …`). A non-projection
/// `x = …` is handled by the plain reassigned-let collector.
fn collect_projection_bases(body: &[Statement], out: &mut std::collections::BTreeSet<String>) {
    fn base_of(expr: &Expr) -> Option<&String> {
        match expr {
            Expr::Identifier(name) => Some(name),
            Expr::Field(inner, _) | Expr::Index(inner, _) => base_of(inner.as_ref()),
            _ => None,
        }
    }
    for s in body {
        match s {
            Statement::Assign(lhs, _) if !matches!(lhs, Expr::Identifier(_)) => {
                if let Some(base) = base_of(lhs) {
                    out.insert(base.clone());
                }
            }
            Statement::ArrowAssign {
                target: Some(lhs), ..
            } if !matches!(lhs.as_ref(), Expr::Identifier(_)) => {
                if let Some(base) = base_of(lhs) {
                    out.insert(base.clone());
                }
            }
            Statement::Guarded(_, inner)
            | Statement::Block(inner)
            | Statement::SyncBlock(inner)
            | Statement::Defer(inner)
            | Statement::Mutex(inner) => collect_projection_bases(inner, out),
            Statement::Foreach { body: inner, .. } => collect_projection_bases(inner, out),
            Statement::Match { arms, .. } => {
                for arm in arms {
                    collect_projection_bases(&arm.body, out);
                }
            }
            _ => {}
        }
    }
}
