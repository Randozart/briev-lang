use crate::analysis::transition_graph;
use crate::ast::{BinaryOpKind, Expr, Statement, TopLevel, Type};
use crate::backend::llvm::emit_stmt::emit_statement;
use crate::backend::llvm::{
    FoldParam, FunctionGuard, LlvmBackend, find_perfect_hash, sparsity_ratio,
};
use std::collections::HashMap;
use std::fmt::Write;

impl LlvmBackend {
    // ── REACTOR LOOP ──────────────────────────────────────────
    //
    // Why two dispatch modes (sequential + parallel):
    //
    // Sequential is the fallback for any program where we cannot prove
    // conflict-freedom. It evaluates ALL preconditions first, then fires
    // each txn body. Ordering preconditions before bodies means that if
    // one txn fires and modifies state, subsequent txns still see the
    // pre-tick state for their pre-checks — a txn's decision to fire is
    // based on the state at tick start, not mid-tick modifications.
    //
    // Parallel adds a %fired_mask (bitmask) to track which fields have
    // been written by any previously-fired txn. Before firing, a txn
    // checks (fired_mask & write_mask) == 0 — if any of its written fields
    // were already written by a prior parallel txn, it skips. This avoids
    // the write-after-write hazard without locking.
    //
    // Both modes emit @cell_persistent_ticks(ptr %state) at the end of
    // every tick. This is a single call site for all dispatch paths that
    // ensures cell instances with persistent bodies tick once per reactor
    // cycle. See emit_toplevel.rs.
    pub(crate) fn emit_reactor(
        &mut self,
        out: &mut String,
        txns: &[(String, &crate::ast::Transaction)],
        fusable: &[(String, String)],
    ) {
        self.emit_reactor_named(out, txns, fusable, "reactor_tick", 0);
    }

    /// Emit one reactor tick function under an explicit name.
    ///
    /// 2026-11-16 (per-worker arena plan, Stage 2a): a program that pins nodes
    /// with `on thread <N>` emits one tick per worker — `@reactor_tick` for
    /// worker 0 (which main calls inline) and `@reactor_tick_w<N>` for the
    /// rest, each containing only its worker's nodes. Everything else about
    /// the emission is the single-worker path, so the default program's IR is
    /// untouched.
    pub(crate) fn emit_reactor_named(
        &mut self,
        out: &mut String,
        txns: &[(String, &crate::ast::Transaction)],
        fusable: &[(String, String)],
        fn_name: &str,
        worker: u32,
    ) {
        // 2026-11-16 (thread-lane E3): select this worker's arena slots for the
        // whole body — `emit_arena_init/alloc/fini` read `current_worker`.
        let saved_worker = self.current_worker;
        self.current_worker = worker;
        self.fused_to_first.clear();
        for (a, b) in fusable {
            let fn_ = format!("{}_{}_fused", a, b);
            self.fused_to_first.insert(fn_, a.clone());
        }
        let mut used_fused: std::collections::HashSet<String> = std::collections::HashSet::new();
        let mut dispatch: Vec<String> = Vec::new();
        let mut fused_txns: std::collections::HashSet<String> = std::collections::HashSet::new();
        for (a, b) in fusable {
            let fn_ = format!("{}_{}_fused", a, b);
            if used_fused.contains(&fn_) {
                continue;
            }
            used_fused.insert(fn_.clone());
            fused_txns.insert(a.clone());
            fused_txns.insert(b.clone());
            dispatch.push(fn_);
        }
        for (n, t) in txns {
            if !fused_txns.contains(n) && t.is_reactive {
                dispatch.push(n.clone());
            }
        }

        // 2026-10-17 (readiness gate 1): honor-or-refuse. The reactor tick
        // cannot honestly honor a watchdog: the fire must LATCH the node off
        // across ticks (a bare in-tick check would re-fire the handler every
        // tick while the condition stays false), which needs latch machinery
        // this dispatch does not have. Rather than the historical silent
        // drop, refuse the compile and say the fix. (Async-BODY nodes are
        // honored in emit_async_phase — the Family-H sequential phase can
        // halt the main loop. Counter-fold and direct-SSA dispatches honor
        // via emit_watchdog_gate.)
        for (n, t) in txns {
            if t.is_reactive && t.contract.watchdog.is_some() && dispatch.contains(n) {
                eprintln!(
                    "error: node '{}' declares a watchdog (`?[...] -> ...`), but its dispatch is \
the reactor tick — a watchdog there must latch the node off across ticks, which this \
dispatch cannot do. Give the node a bounded counter with increments (it then folds \
to a counter engine that honors the watchdog), or restructure it into a program whose \
multi-node SSA loop can honor the gate.",
                    n
                );
                std::process::exit(1);
            }
        }

        // 2026-07-27: Select reactor_tick attribute based on whether any
        // reactive txn has unguarded FFI. Guarded FFI (inside `when` blocks)
        // is outlined into cold functions — the hot path stays argmem: readwrite.
        // Unguarded FFI (top-level prints, FFI calls outside guards) forces
        // memory(readwrite) because the call is in the hot path of every tick.
        // 2026-07-31: Phase 2 (§7.4) — the per-txn unguarded-FFI set is computed
        // once in the transition graph (has_unguarded_ffi) instead of re-walking
        // bodies here.
        let has_unguarded = self
            .ctx
            .transition_graph
            .as_ref()
            .map_or(false, |g| !g.has_unguarded_ffi.is_empty());
        let rct_attr = if has_unguarded || self.ctx.browser_frames {
            "#2"
        } else {
            "#12"
        };
        writeln!(
            out,
            "define void @{}(ptr noalias nocapture %state) local_unnamed_addr {} {{",
            fn_name, rct_attr
        )
        .ok();
        writeln!(out, "  entry:").ok();
        // 2026-06-27: Clear ssa_old regs at reactor_tick entry — they may
        // contain stale entries from the main function emit (e.g., from
        // emit_ssa_main's per-field phi setup or emit_stmt's ssa_old reg
        // update). Without this, inline txn body identifier lookups find
        // stale register names not defined in this function.
        self.fun.ssa_old_int_regs.clear();
        self.fun.ssa_old_float_regs.clear();
        // Arena init: shared arena for all txns in this tick.
        // Previously each @txn_name had its own 64KB arena (Approach 2),
        // but inlining shares one arena across all txns, saving memory.
        self.emit_arena_init(out, "  ");
        self.sampled_triggers.clear();
        let trigger_snapshot: Vec<(String, crate::ast::TriggerDeclaration)> = self
            .ctx
            .trigger_names
            .iter()
            .filter_map(|tn| self.ctx.triggers.get(tn).map(|t| (tn.clone(), t.clone())))
            .collect();
        for (tn, t) in &trigger_snapshot {
            let sz = format!("%sz_{}", tn);
            self.emit_trg_load(out, "  ", &sz, &t.address, &t.ty);
            self.sampled_triggers.insert(tn.clone(), sz);
        }

        if dispatch.is_empty() {
            self.emit_arena_fini(out, "  ");
            self.emit_cell_tick_call(out);
            writeln!(out, "  ret void").ok();
        } else if !self.ctx.browser_frames
            && !self.reactor_trace_active()
            && fusable.is_empty()
            && dispatch.len() >= 2
            && crate::analysis::transition_graph::is_uniform_body_group(txns)
        {
            // 2026-08-31 (plan abv-gpu-by-default): accel kernels dispatch
            // through their wrapper — see the per-node branch below.
            if self.accel_kernel_idx.contains_key(&dispatch[0]) {
                writeln!(out, "  call void @txn_{}(ptr %state)", dispatch[0]).ok();
            } else {
                self.emit_inline_txn_body(out, "  ", txns, &dispatch[0]);
            }
            self.emit_cell_tick_call(out);
            self.emit_arena_fini(out, "  ");
            writeln!(out, "  ret void").ok();
        } else {
            let pre_regs = self.sample_tick_guards(out, txns, &dispatch);
            // Snapshot every node's decision and operands before any body in
            // this tick can mutate the state that later guards read.
            let fire_regs = self.sample_trace_decisions(out, txns, &dispatch, &pre_regs);
            for (i, txn_name) in dispatch.iter().enumerate() {
                let b = format!("b{}", i);
                let c = format!("ck{}", i);
                let pr = &pre_regs[i];
                let pr_i1 = if fire_regs.is_empty() {
                    let reg = self.fun.gen_reg();
                    writeln!(out, "  {} = trunc i8 {} to i1", reg, pr).ok();
                    reg
                } else {
                    fire_regs[i].clone()
                };
                writeln!(out, "  br i1 {}, label %{}, label %{}", pr_i1, b, c).ok();
                writeln!(out, "{}:", b).ok();
                // 2026-09-07 (noalias via dispatch): for multi-txn ticks,
                // call @txn_<name> as a separate function instead of inlining.
                // The @txn_* function carries `noalias nocapture` on its %state
                // parameter (state_ptr_param), so LLVM can promote field loads
                // to SSA registers within the transaction body — impossible
                // when the body is inlined into reactor_tick.
                //
                // Single-txn ticks stay inlined: no benefit from a function
                // boundary when there's only one txn.
                //
                // Accel kernel nodes always dispatch through their wrapper
                // (@txn_<name>: runtime init + device gate + launch).
                // RBV needs the node's own commit and DOM flush context.
                if self.ctx.browser_frames
                    || self.accel_kernel_idx.contains_key(txn_name)
                    || dispatch.len() >= 2
                {
                    writeln!(out, "  call void @txn_{}(ptr %state)", txn_name).ok();
                } else {
                    self.emit_inline_txn_body(out, "  ", txns, txn_name);
                }
                writeln!(out, "  br label %{}", c).ok();
                writeln!(out, "{}:", c).ok();
            }
            // Tick persistent cell! instances every reactor cycle.
            self.emit_arena_fini(out, "  ");
            self.emit_cell_tick_call(out);
            writeln!(out, "  ret void").ok();
        }
        writeln!(out, "}}").ok();
        writeln!(out).ok();
        self.current_worker = saved_worker;
    }

    /// Convert sampled guard bytes to i1 and emit one trace record per node
    /// before any body in this tick can change the sampled state.
    fn sample_trace_decisions(
        &mut self,
        out: &mut String,
        txns: &[(String, &crate::ast::Transaction)],
        dispatch: &[String],
        pre_regs: &[String],
    ) -> Vec<String> {
        if !self.reactor_trace_active() {
            return Vec::new();
        }
        let mut fire_regs = Vec::with_capacity(pre_regs.len());
        for pr in pre_regs {
            let fire = self.fun.gen_reg();
            writeln!(out, "  {} = trunc i8 {} to i1", fire, pr).ok();
            fire_regs.push(fire);
        }
        for (i, txn_name) in dispatch.iter().enumerate() {
            let first = self.resolve_dispatch_first_txn(txn_name);
            let Some((_, txn)) = txns.iter().find(|(name, _)| name == &first) else {
                continue;
            };
            self.emit_trace_node(out, "  ", Some(&fire_regs[i]), txn);
        }
        fire_regs
    }

    /// Sample all guards before any firing can change another node's inputs.
    fn sample_tick_guards(
        &self,
        out: &mut String,
        txns: &[(String, &crate::ast::Transaction)],
        dispatch: &[String],
    ) -> Vec<String> {
        dispatch
            .iter()
            .enumerate()
            .map(|(i, name)| {
                if !self.dispatch_has_pre(txns, name) {
                    return "1".to_string();
                }
                let reg = format!("%pr{i}");
                let txn = self.resolve_dispatch_first_txn(name);
                writeln!(out, "  {reg} = call i8 @pre_{txn}(ptr %state)").ok();
                reg
            })
            .collect()
    }

    /// Web modules omit the empty cell helper supplied by threaded mains.
    fn emit_cell_tick_call(&self, out: &mut String) {
        if !self.ctx.browser_frames || !self.persistent_cell_ticks_absent() {
            writeln!(out, "  call void @cell_persistent_ticks(ptr %state)").ok();
        }
    }

    // ── RANGE EXTRACTION ──────────────────────────────────────
    //
    // Extracts [lo, hi) range bounds from precondition expressions for
    // !range metadata annotation. Only handles simple patterns:
    //   And(Lt(x, N), Ge(x, 0))  →  x: (0, N)
    //   Gt(x, M)                 →  x: (M+1, MAX)
    //
    // Why this lives in dispatch.rs instead of emit_toplevel.rs with the
    // !range emission: the range extraction happens during the same pass
    // that builds the dispatch mask, and both share the field_index_map.
    // The ranges are consumed by emit_precondition_check in emit_toplevel.rs.
    pub(crate) fn extract_ranges(pre: &Expr) -> HashMap<String, (i64, i64)> {
        let mut r = HashMap::new();
        // Empty constants map — extract_ranges is called from emit_transaction
        // where constants are resolved via ctx.constants if needed.
        // The actual constants lookup happens in the emit-to-plevel wrapper.
        Self::extract_ranges_inner(pre, &mut r, None);
        r
    }

    /// 2026-07-27: Extract ranges with constant resolution. When the RHS is an
    /// Expr::Identifier (e.g., `[ops < TOTAL]` where TOTAL is a const), resolve
    /// the constant value from the provided map. Falls back to no range if the
    /// constant isn't in the map.
    pub(crate) fn extract_ranges_with_constants(
        pre: &Expr,
        constants: &HashMap<String, (Type, Expr)>,
    ) -> HashMap<String, (i64, i64)> {
        let mut r = HashMap::new();
        Self::extract_ranges_inner(pre, &mut r, Some(constants));
        r
    }
    // 2026-07-04: Unwrap Cast(inner, Int) to find the underlying field name.
    // Ptr<T> fields use "ptr_field as Int" in contracts to constrain the
    // pointer's address range (e.g., [ptr as Int >= BASE && ptr as Int < END]).
    // Without unwrapping, these patterns fall through to @llvm.assume and
    // never produce !range metadata.
    // Other paths for range extraction:
    // - Bare Identifier(n): direct field name (Int, Bool, etc.)
    // - Cast(Identifier(n), Int): Ptr<T> field address range
    fn unwrap_cast_to_ident(e: &Expr) -> Option<&str> {
        match e {
            // 2026-07-31: Phase 3 (§8.4) — cast-to-Int matched against the
            // canonical Type::int() (a bootstrap primitive) instead of the
            // type-name string.
            Expr::Cast(inner, t) if *t == crate::ast::Type::int() => {
                Self::unwrap_cast_to_ident(inner)
            }
            Expr::Identifier(n) => Some(n.as_str()),
            _ => None,
        }
    }
    /// 2026-07-27: Resolve an Expr to a decimal value, either directly (Decimal)
    /// or via constant lookup (Identifier). Returns None if not resolvable.
    fn resolve_to_i64(
        expr: &Expr,
        constants: Option<&HashMap<String, (Type, Expr)>>,
    ) -> Option<i64> {
        match expr {
            Expr::Decimal(v) => Some(*v),
            Expr::Identifier(name) => {
                if let Some(cm) = constants {
                    if let Some((_, Expr::Decimal(v))) = cm.get(name.as_str()) {
                        return Some(*v);
                    }
                }
                None
            }
            _ => None,
        }
    }

    pub(crate) fn extract_ranges_inner(
        expr: &Expr,
        r: &mut HashMap<String, (i64, i64)>,
        constants: Option<&HashMap<String, (Type, Expr)>>,
    ) {
        match expr {
            Expr::BinaryOp(BinaryOpKind::And, l, rgt) => {
                Self::extract_ranges_inner(l, r, constants);
                Self::extract_ranges_inner(rgt, r, constants);
            }
            Expr::BinaryOp(BinaryOpKind::Lt, l, rgt) => {
                if let Some(n) = Self::unwrap_cast_to_ident(l.as_ref()) {
                    if let Some(v) = Self::resolve_to_i64(rgt.as_ref(), constants) {
                        let e = r.entry(n.to_string()).or_insert((i64::MIN, i64::MAX));
                        if v < e.1 {
                            e.1 = v;
                        }
                    }
                }
            }
            Expr::BinaryOp(BinaryOpKind::Le, l, rgt) => {
                if let Some(n) = Self::unwrap_cast_to_ident(l.as_ref()) {
                    if let Some(v) = Self::resolve_to_i64(rgt.as_ref(), constants) {
                        let e = r.entry(n.to_string()).or_insert((i64::MIN, i64::MAX));
                        if v + 1 < e.1 {
                            e.1 = v + 1;
                        }
                    }
                }
            }
            Expr::BinaryOp(BinaryOpKind::Ge, l, rgt) => {
                if let Some(n) = Self::unwrap_cast_to_ident(l.as_ref()) {
                    if let Some(v) = Self::resolve_to_i64(rgt.as_ref(), constants) {
                        let e = r.entry(n.to_string()).or_insert((i64::MIN, i64::MAX));
                        if v > e.0 {
                            e.0 = v;
                        }
                    }
                }
            }
            Expr::BinaryOp(BinaryOpKind::Gt, l, rgt) => {
                if let Some(n) = Self::unwrap_cast_to_ident(l.as_ref()) {
                    if let Some(v) = Self::resolve_to_i64(rgt.as_ref(), constants) {
                        let e = r.entry(n.to_string()).or_insert((i64::MIN, i64::MAX));
                        if v + 1 > e.0 {
                            e.0 = v + 1;
                        }
                    }
                }
            }
            _ => {}
        }
    }

    // ── DISPATCH HELPERS ─────────────────────────────────────
    pub(crate) fn resolve_dispatch_first_txn(&self, name: &str) -> String {
        self.fused_to_first
            .get(name)
            .cloned()
            .unwrap_or_else(|| name.to_string())
    }
    pub(crate) fn dispatch_has_pre(
        &self,
        txns: &[(String, &crate::ast::Transaction)],
        name: &str,
    ) -> bool {
        let first = self.resolve_dispatch_first_txn(name);
        txns.iter()
            .find(|(n, _)| n == &first)
            .map(|(_, t)| !matches!(t.contract.pre_condition, Expr::Bool(true)))
            .unwrap_or(false)
    }

    // ── WRITE MASKS (Parallel Dispatch) ──────────────────────
    //
    // Precomputes a bitmask per transaction where bit N is set if the txn
    // writes to field at index N in field_index_map.
    //
    // 2026-07-31: Phase 3 (§8.3) — the mask is u128 and the EMITTED width is
    // i128 when field_index_map.len() > 64 (write_mask_type), so the 65th+
    // field is no longer silently dropped (the old `idx < 64` gate discarded
    // it). A u128 mask saturates any practical state size; a field index of
    // 128+ is a layout pathology that would need a wider mask (noted here).
    pub(crate) fn build_write_masks(&mut self, items: &[TopLevel]) {
        self.txn_write_masks.clear();
        for item in items {
            if let TopLevel::Transaction(t) = item {
                let writes = crate::backend::collect_assigned_identifiers(&t.body);
                let mut mask = 0u128;
                for w in &writes {
                    if let Some(&idx) = self.ctx.field_index_map.get(w.as_str()) {
                        if idx < 128 {
                            mask |= 1u128 << idx;
                        }
                    }
                }
                self.txn_write_masks.insert(t.name.clone(), mask);
            }
        }
    }

    /// LLVM integer type for write-mask arithmetic: i128 when the program has
    /// more than 64 state fields, else i64.
    ///
    /// 2026-07-31: Phase 3 (§8.3) — derived from field_index_map.len(), not a
    /// hardcoded 64-bit assumption. The `%fired_mask` alloca, and/or/icmp ops
    /// must all use the same width.
    fn write_mask_type(&self) -> &'static str {
        if self.ctx.field_index_map.len() > 64 {
            "i128"
        } else {
            "i64"
        }
    }

    // ── THREADED DISPATCH (explicit workers via `on thread <N>`) ──────────
    //
    // 2026-11-16 (per-worker arena plan, Stage 2a): a pinned program gets one
    // tick function per worker, a function-pointer table for the pool, and the
    // threaded main loop. Worker 0's tick keeps the canonical `@reactor_tick`
    // name and is called inline by main; every other worker runs its own
    // `@reactor_tick_w<N>` on an OS thread created by `briev_workers_start`.
    //
    // The frontend has already proved the slices independent (distinct
    // globals, at most one observable sink, at most one allocating worker), so
    // this emitter only has to partition and emit — no extra guards here.
    pub(crate) fn emit_threaded_dispatch(
        &mut self,
        out: &mut String,
        txns: &[(String, &crate::ast::Transaction)],
        fusable: &[(String, String)],
        has_wake_triggers: bool,
    ) {
        let plan = self.ctx.thread_plan.clone();
        let ordered = !plan.ordered_guards.is_empty();
        let workers = plan.worker_count.max(1);
        // 2026-11-16 (thread-lane E4): the partition must be total. If the
        // program needs the arena, every worker must own a triple — a missing
        // one means the injection was dropped (the invalid-`%State` failure) or
        // that a future field injection was forgotten. Failing here turns that
        // class of mistake into a test-time error instead of a wrong program.
        debug_assert!(
            self.ctx.needs_arena.is_empty() || self.arena_workers.len() == workers as usize,
            "threaded dispatch with {} workers but {} arena triples — every              worker needs its own arena slots",
            workers,
            self.arena_workers.len()
        );
        let mut slices: Vec<Vec<(String, &crate::ast::Transaction)>> =
            (0..workers).map(|_| Vec::new()).collect();
        for (name, txn) in txns {
            let worker = plan.effective_worker_of(name);
            slices[worker as usize].push((name.clone(), *txn));
        }

        // Pool ABI. The table holds `workers` entries; entry 0 is null because
        // main runs worker 0 itself.
        writeln!(
            out,
            "declare i64 @briev_workers_start(i64, ptr, ptr) local_unnamed_addr"
        )
        .ok();
        writeln!(
            out,
            "declare void @briev_workers_release() local_unnamed_addr"
        )
        .ok();
        writeln!(out, "declare void @briev_workers_wait() local_unnamed_addr").ok();
        writeln!(out, "declare void @briev_workers_stop() local_unnamed_addr").ok();

        // One tick per worker, worker 0 first so its body keeps its usual name
        // and position in the output.
        for (worker, slice) in slices.iter().enumerate() {
            let fn_name = tick_name(worker);
            if ordered {
                self.emit_ordered_worker(out, slice, &fn_name);
            } else {
                let slice_fusable = slice_fusable_pairs(fusable, slice);
                self.emit_reactor_named(out, slice, &slice_fusable, &fn_name, worker as u32);
            }
        }
        if ordered {
            self.emit_ordered_guard_sampler(out, txns);
        }
        self.ctx.has_reactor_tick = true;
        self.emit_worker_table(out, &slices);
        // 2026-11-16: `emit_reactor_named` calls `@cell_persistent_ticks` on
        // every tick, but the definition is only emitted when the program has
        // persistent cells (`emit_persistent_cell_ticks` returns early
        // otherwise). The direct-SSA path never calls it, so the gap was
        // invisible; the threaded lane must not emit a call to a symbol that
        // does not exist. Emit the empty tick when there is nothing to tick.
        if self.persistent_cell_ticks_absent() {
            writeln!(
                out,
                "define void @cell_persistent_ticks({}) local_unnamed_addr {{",
                self.ctx.state_ptr_param
            )
            .ok();
            writeln!(out, "  ret void").ok();
            writeln!(out, "}}").ok();
            writeln!(out).ok();
        }
        self.warnings.push(format!(
            "info: program dispatched via threaded reactor loop ({} workers)",
            workers
        ));
        if has_wake_triggers {
            writeln!(out, "declare void @__rt_wait() local_unnamed_addr").ok();
        }
        self.fun.begin_function();
        if !self.ctx.no_main {
            self.emit_main(out, has_wake_triggers);
        }
        if has_wake_triggers {
            self.emit_wake_metadata(out);
        }
    }

    /// Ordered dispatch consumes only the decisions published before release.
    /// Transactions use the normal body emitter with the measured guard as
    /// their dispatch authority. In particular, a fused body cannot bypass it.
    fn emit_ordered_worker(
        &self,
        out: &mut String,
        nodes: &[(String, &crate::ast::Transaction)],
        tick: &str,
    ) {
        writeln!(out, "define void @{tick}(ptr %state) {{").ok();
        writeln!(out, "entry:").ok();
        for (index, (name, txn)) in nodes.iter().filter(|(_, txn)| txn.is_reactive).enumerate() {
            if matches!(txn.contract.pre_condition, Expr::Bool(true)) {
                writeln!(out, "  call void @txn_{name}(ptr %state)").ok();
                continue;
            }
            let slot = self.ctx.thread_plan.ordered_guards[name];
            writeln!(
                out,
                "  %decision{index} = load i1, ptr {}, align 1",
                self.ordered_guard_slot(slot)
            )
            .ok();
            writeln!(
                out,
                "  br i1 %decision{index}, label %fire{index}, label %next{index}\nfire{index}:\n  call void @txn_{name}(ptr %state)\n  br label %next{index}\nnext{index}:"
            ).ok();
        }
        writeln!(out, "  ret void\n}}\n").ok();
    }

    fn ordered_guard_slot(&self, slot: usize) -> String {
        let count = self.ctx.thread_plan.ordered_guards.len();
        format!(
            "getelementptr inbounds ([{count} x i1], ptr @__briev_worker_guards, i64 0, i64 {slot})"
        )
    }

    /// The release barrier publishes these bytes to workers. The completion
    /// barrier precedes the next sample, so no worker can still be reading.
    fn emit_ordered_guard_sampler(
        &mut self,
        out: &mut String,
        txns: &[(String, &crate::ast::Transaction)],
    ) {
        let plan = self.ctx.thread_plan.clone();
        let guards = &plan.ordered_guards;
        let mut order: Vec<_> = guards.iter().collect();
        order.sort_unstable_by_key(|(_, slot)| **slot);
        writeln!(
            out,
            "@__briev_worker_guards = private global [{} x i1] zeroinitializer",
            guards.len()
        )
        .ok();
        writeln!(
            out,
            "define internal void @__briev_sample_worker_guards(ptr %state) {{\nentry:"
        )
        .ok();
        if self.reactor_trace_active() {
            // #278: ordered guards are sampled before the worker release; the
            // operand snapshot must happen here too, while the state is still
            // stable and before any worker body can race with a reload.
            for (name, txn) in txns.iter().filter(|(_, txn)| txn.is_reactive) {
                let eligible = guards.get(name).map(|&slot| {
                    let raw = format!("%raw{slot}");
                    let eligible = format!("%eligible{slot}");
                    writeln!(out, "  {raw} = call i8 @pre_{name}(ptr %state)").ok();
                    writeln!(out, "  {eligible} = trunc i8 {raw} to i1").ok();
                    writeln!(
                        out,
                        "  store i1 {eligible}, ptr {}, align 1",
                        self.ordered_guard_slot(slot)
                    )
                    .ok();
                    eligible
                });
                let worker = plan.effective_worker_of(name);
                self.emit_trace_node(out, "  ", eligible.as_deref(), txn);
            }
        } else {
            for (name, &slot) in order {
                writeln!(
                    out,
                    "  %raw{slot} = call i8 @pre_{name}(ptr %state)\n  %eligible{slot} = trunc i8 %raw{slot} to i1\n  store i1 %eligible{slot}, ptr {}, align 1",
                    self.ordered_guard_slot(slot)
                ).ok();
            }
        }
        writeln!(out, "  ret void\n}}\n").ok();
    }

    /// The emitted function-pointer table the runtime pool indexes.
    ///
    /// Entry 0 is a null pointer: worker 0 is the calling thread, which invokes
    /// `@reactor_tick` directly. Keeping the table dense (one entry per worker)
    /// means the runtime's index arithmetic is the worker number itself.
    fn emit_worker_table(
        &mut self,
        out: &mut String,
        slices: &[Vec<(String, &crate::ast::Transaction)>],
    ) {
        let workers = slices.len();
        let entries: Vec<String> = (0..workers)
            .map(|worker| {
                if worker == 0 {
                    "ptr null".to_string()
                } else {
                    format!("ptr @{}", tick_name(worker))
                }
            })
            .collect();
        writeln!(
            out,
            "@__briev_worker_fns = internal constant [{} x ptr] [{}]",
            workers,
            entries.join(", ")
        )
        .ok();
        writeln!(out).ok();
    }

    // ── PARALLEL DISPATCH REACTOR ────────────────────────────
    //
    // Emits a reactor_tick that fires conflict-free transactions in parallel.
    // Unlike the sequential reactor (which chains every txn unconditionally),
    // this version tracks which fields have been written via a %fired_mask.
    //
    // Why a mask instead of locks or transactions: the compiler has complete
    // knowledge of every transaction's write set at compile time. A simple
    // bitmask check (load-and-test) is cheaper than any lock acquire or
    // transactional memory instruction. The mask is only 8 bytes on the stack
    // and the check is 3 ALU ops per txn.
    pub(crate) fn emit_parallel_reactor(
        &mut self,
        out: &mut String,
        txns: &[(String, &crate::ast::Transaction)],
        fusable: &[(String, String)],
    ) {
        self.fused_to_first.clear();
        for (a, b) in fusable {
            let fn_ = format!("{}_{}_fused", a, b);
            self.fused_to_first.insert(fn_, a.clone());
        }
        let mut used_fused: std::collections::HashSet<String> = std::collections::HashSet::new();
        let mut dispatch: Vec<String> = Vec::new();
        let mut fused_txns: std::collections::HashSet<String> = std::collections::HashSet::new();
        for (a, b) in fusable {
            let fn_ = format!("{}_{}_fused", a, b);
            if used_fused.contains(&fn_) {
                continue;
            }
            used_fused.insert(fn_.clone());
            fused_txns.insert(a.clone());
            fused_txns.insert(b.clone());
            dispatch.push(fn_);
        }
        for (n, t) in txns {
            if !fused_txns.contains(n) && t.is_reactive {
                dispatch.push(n.clone());
            }
        }

        // 2026-07-27: Same FFI-aware attribute selection as emit_reactor.
        // 2026-07-31: Phase 2 (§7.4) — consumes the transition graph's
        // has_unguarded_ffi set instead of re-walking bodies.
        let has_unguarded = self
            .ctx
            .transition_graph
            .as_ref()
            .map_or(false, |g| !g.has_unguarded_ffi.is_empty());
        let rct_attr = if has_unguarded { "#2" } else { "#12" };
        writeln!(
            out,
            "define void @reactor_tick({}) local_unnamed_addr {} {{",
            self.ctx.state_ptr_param, rct_attr
        )
        .ok();
        writeln!(out, "  entry:").ok();
        // 2026-07-01: When the thread pool is active (async txns), the worker
        // threads execute the bodies in parallel on the correct state snapshot.
        // The main thread's reactor_tick must be a no-op — the workers handle
        // everything, synchronized via __barrier_release__/__barrier_wait__.
        if self.has_async_txns && !self.is_lightweight_async {
            writeln!(out, "  ret void").ok();
            writeln!(out, "}}").ok();
            writeln!(out).ok();
            return;
        }
        // 2026-06-27: Clear ssa_old regs at reactor_tick entry (same
        // rationale as the sequential reactor counterpart).
        self.fun.ssa_old_int_regs.clear();
        self.fun.ssa_old_float_regs.clear();
        // Arena init for parallel reactor — shared across all parallel txns.
        self.emit_arena_init(out, "  ");
        self.sampled_triggers.clear();
        let trigger_snapshot: Vec<(String, crate::ast::TriggerDeclaration)> = self
            .ctx
            .trigger_names
            .iter()
            .filter_map(|tn| self.ctx.triggers.get(tn).map(|t| (tn.clone(), t.clone())))
            .collect();
        for (tn, t) in &trigger_snapshot {
            let sz = format!("%sz_{}", tn);
            self.emit_trg_load(out, "  ", &sz, &t.address, &t.ty);
            self.sampled_triggers.insert(tn.clone(), sz);
        }

        // 2026-07-31: Phase 3 (§8.3) — fired-mask width derived from the state
        // field count (i128 when >64 fields) instead of a hardcoded i64.
        let wmt = self.write_mask_type();
        writeln!(out, "  %fired_mask = alloca {}, align 8", wmt).ok();
        writeln!(out, "  store {} 0, ptr %fired_mask", wmt).ok();

        if dispatch.is_empty() {
            self.emit_arena_fini(out, "  ");
            writeln!(out, "  ret void").ok();
        } else {
            let n = dispatch.len();
            for (i, txn_name) in dispatch.iter().enumerate() {
                let has_pre = self.dispatch_has_pre(txns, txn_name);
                if has_pre {
                    let first_txn = self.resolve_dispatch_first_txn(txn_name);
                    writeln!(out, "  %pr{} = call i8 @pre_{}(ptr %state)", i, first_txn).ok();
                } else {
                    writeln!(out, "  %pr{} = add i8 0, 1", i).ok();
                }
            }
            // #278: snapshot every decision and operand before any body fires.
            let pre_regs: Vec<String> = (0..n).map(|i| format!("%pr{i}")).collect();
            let trace_fire = self.sample_trace_decisions(out, txns, &dispatch, &pre_regs);

            for i in 0..n {
                let txn_name = &dispatch[i];
                let b = format!("b{}", i);
                let next_c = format!("ck{}", i + 1);

                if i == 0 {
                    let pr0_i1 = self.parallel_pre_i1(out, "%pr0", trace_fire.first());
                    writeln!(out, "  br i1 {}, label %b0, label %ck1", pr0_i1).ok();
                } else {
                    let c = format!("ck{}", i);
                    writeln!(out, "{}:", c).ok();
                    let wm = self.txn_write_masks.get(txn_name).copied().unwrap_or(0);
                    if wm == 0 {
                        let pre = format!("%pr{}", i);
                        let pr_i1 = self.parallel_pre_i1(out, &pre, trace_fire.get(i));
                        writeln!(out, "  br i1 {}, label %{}, label %{}", pr_i1, b, next_c).ok();
                    } else {
                        let fm = format!("%fm{}", i);
                        let ca = format!("%ca{}", i);
                        let nc = format!("%nc{}", i);
                        // 2026-07-31: Phase 3 (§8.3) — mask width derived from
                        // field count (i128 when >64 fields).
                        let wmt = self.write_mask_type();
                        writeln!(out, "  {} = load {}, ptr %fired_mask", fm, wmt).ok();
                        writeln!(out, "  {} = and {} {}, {}", ca, wmt, fm, wm).ok();
                        writeln!(out, "  {} = icmp eq {} {}, 0", nc, wmt, ca).ok();
                        let nc_i8 = self.fun.gen_reg();
                        writeln!(out, "  {} = zext i1 {} to i8", nc_i8, nc).ok();
                        writeln!(out, "  %can{} = and i8 %pr{}, {}", i, i, nc_i8).ok();
                        let can_i1 = self.fun.gen_reg();
                        writeln!(out, "  {} = trunc i8 %can{} to i1", can_i1, i).ok();
                        writeln!(out, "  br i1 {}, label %{}, label %{}", can_i1, b, next_c).ok();
                    }
                }
            }

            for i in 0..n {
                let txn_name = &dispatch[i];
                let b = format!("b{}", i);
                let next_c = format!("ck{}", i + 1);
                let wm = self.txn_write_masks.get(txn_name).copied().unwrap_or(0);
                writeln!(out, "{}:", b).ok();
                // Inline txn body — shares arena across parallel txns.
                self.emit_inline_txn_body(out, "  ", txns, txn_name);
                if wm != 0 {
                    let fm = format!("%fm{}a", i);
                    let fmu = format!("%fm{}b", i);
                    // 2026-07-31: Phase 3 (§8.3) — mask width derived from
                    // field count (i128 when >64 fields).
                    let wmt = self.write_mask_type();
                    writeln!(out, "  {} = load {}, ptr %fired_mask", fm, wmt).ok();
                    writeln!(out, "  {} = or {} {}, {}", fmu, wmt, fm, wm).ok();
                    writeln!(out, "  store {} {}, ptr %fired_mask", wmt, fmu).ok();
                }
                writeln!(out, "  br label %{}", next_c).ok();
            }

            writeln!(out, "ck{}:", n).ok();
            self.emit_arena_fini(out, "  ");
            writeln!(out, "  ret void").ok();
        }
        writeln!(out, "}}").ok();
        writeln!(out).ok();
    }

    /// Use the already-sampled trace decision when tracing is active, or
    /// materialize the `trunc i8 %pr -> i1` the default path emits.
    fn parallel_pre_i1(&mut self, out: &mut String, pre: &str, traced: Option<&String>) -> String {
        if let Some(reg) = traced {
            return reg.clone();
        }
        let reg = self.fun.gen_reg();
        writeln!(out, "  {} = trunc i8 {} to i1", reg, pre).ok();
        reg
    }

    // ── INLINE TXN BODY HELPER ──────────────────────────────────
    //
    // Emits a txn body inline within the reactor_tick function instead of
    // calling it as a separate @txn_name function. Uses FunctionGuard RAII
    // to save/restore all FunctionContext fields, preventing cross-txn
    // state contamination without manual per-field clone/restore.
    //
    // 2026-06-29: Replaced manual 7-field save/restore with FunctionGuard.
    // The guard clones the entire FunctionContext at scope entry and restores
    // it on drop. This ensures new FunctionContext fields are automatically
    // protected without editing this function.
    fn emit_inline_txn_body(
        &mut self,
        out: &mut String,
        indent: &str,
        txns: &[(String, &crate::ast::Transaction)],
        txn_name: &str,
    ) {
        let first_name = self.resolve_dispatch_first_txn(txn_name);
        if let Some((_, txn)) = txns.iter().find(|(n, _)| n == &first_name) {
            // 2026-06-29: FunctionGuard snapshots ALL FunctionContext state;
            // restore() at the end puts it back. No more forgetting fields.
            let guard = FunctionGuard::new(&self.fun);
            self.fun.invalidate_state_value_cache();

            self.fun.terminated = false;
            self.fun.returns_i64 = false;

            // Emit precondition assume (for LLVM opt) — the br instruction
            // already guards execution, so this is just for metadata.
            if !matches!(txn.contract.pre_condition, crate::ast::Expr::Bool(true)) {
                self.emit_precondition_check(out, &txn.contract.pre_condition, indent);
            }
            for s in &txn.body {
                if self.fun.terminated {
                    break;
                }
                emit_statement(self, out, s, indent);
            }

            // 2026-07-01: Use restore_preserve_counters — SSA register counters
            // (txn_counter, arena_counter) must stay monotonically increasing
            // across inlined bodies to prevent duplicate %t{N}/%dab{N}/%aa{N}
            // registers. Full restore() would rewind counters.
            guard.restore_preserve_counters(&mut self.fun);
            self.fun.invalidate_state_value_cache();
        }
    }

    // ── EXIT CONDITION EXPRESSION ────────────────────────────
    //
    // Validates that every identifier in a #!exit condition references an
    // existing state field, constant, or trigger. This prevents silent
    // reference-to-nowhere bugs where the exit condition always evaluates
    // to false because the field name was mistyped.
    //
    // Why this lives in dispatch.rs: the exit condition is evaluated in the
    // same pass as the main dispatch decision — both need the same
    // field_index_map and trigger_names visibility. Separating it would
    // require duplicating the lookup tables.
    pub(crate) fn check_exit_condition_idents(&self, expr: &Expr) -> Vec<String> {
        let mut errors = Vec::new();
        self.check_exit_condition_idents_inner(expr, &mut errors);
        errors
    }

    pub(crate) fn check_exit_condition_idents_inner(&self, expr: &Expr, errors: &mut Vec<String>) {
        match expr {
            Expr::Identifier(name) => {
                if !self.ctx.field_index_map.contains_key(name)
                    && !self.ctx.constants.contains_key(name)
                    && !self.ctx.trigger_names.contains(name)
                {
                    errors.push(format!(
                        "error: #!exit references unknown variable '{}'\n  note: '{}' is not a state field, constant, or trigger",
                        name, name
                    ));
                }
            }
            Expr::BinaryOp(_, l, r) => {
                self.check_exit_condition_idents_inner(l, errors);
                self.check_exit_condition_idents_inner(r, errors);
            }
            Expr::UnaryOp(_, e) => self.check_exit_condition_idents_inner(e, errors),
            _ => {}
        }
    }
}

/// The emitted tick function name for a worker: worker 0 keeps the canonical
/// `@reactor_tick`, the rest are named after their index.
fn tick_name(worker: usize) -> String {
    if worker == 0 {
        "reactor_tick".to_string()
    } else {
        format!("reactor_tick_w{}", worker)
    }
}

/// The fusable pairs that survive inside one worker's slice. A pair straddling
/// two workers was never fusable (fusion requires sequential execution), and
/// the frontend refuses cross-worker pairs that share state, so dropping them
/// here loses nothing.
fn slice_fusable_pairs(
    fusable: &[(String, String)],
    slice: &[(String, &crate::ast::Transaction)],
) -> Vec<(String, String)> {
    let names: std::collections::HashSet<&str> =
        slice.iter().map(|(name, _)| name.as_str()).collect();
    fusable
        .iter()
        .filter(|(a, b)| names.contains(a.as_str()) && names.contains(b.as_str()))
        .cloned()
        .collect()
}

impl crate::backend::llvm::LlvmBackend {
    /// True when no persistent cell exists, so `@cell_persistent_ticks` was
    /// never defined. Mirrors `emit_persistent_cell_ticks`'s own guard.
    pub(crate) fn persistent_cell_ticks_absent(&self) -> bool {
        !self
            .ctx
            .cell_defs
            .iter()
            .any(|(_, cell)| cell.is_persistent)
    }
}
