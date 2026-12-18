// ── Loop Emission: Counter-Based Strategies ────────────────────
//
// 2026-07-13: Extracted from monolithic loop_engine.rs (4398 lines).
// Implements strategies 1–3 from the loop emission architecture:
//
//   1. PURE COUNTER FOLD (emit_folded_pure_counter):
//      Pure bodies with compile-time constant bound. O(1) single store.
//
//   2. PURE COUNTER PHI (emit_folded_loop, use_phi=true):
//      Pure bodies with runtime-variable bound. Counter-only phi node,
//      no body emission (body precomputed).
//
//   3. HYBRID COUNTER-PHI + MEMORY FIELDS (emit_countable_main, EmitHybridCounterPhi):
//      Non-pure foldable single-txn programs. Single counter phi + per-field
//      load/store. LLVM SROA converts to closed-SSA phis, avoiding the
//      phi-escape problem that blocks the vectorizer.

use crate::backend::llvm::*;
use std::collections::HashMap;
use std::collections::HashSet;
use std::fmt::Write;

/// Configuration for batch-loop mode.
/// When set, the loop is split into an outer structural loop and an inner
/// pure-compute loop. The inner loop runs for `batch_size` iterations without
/// any branch guards, enabling LLVM's if-conversion. The outer loop handles
/// the guard checks (prints, termination) between batches.
///
/// See docs/plans/2026-07-29-loop-peeling-automatic.md
//
// 2026-07-31: BatchInfo removed — the composite-node decomposition
// (emit_version_dag_main) supersedes the heuristic batch-loop. See
// docs/plans/2026-07-30-flat-node-decomposition.md §11.

impl LlvmBackend {
    // ═══════════════════════════════════════════════════════════════
    // Strategy 1: Pure Counter Fold
    // ═══════════════════════════════════════════════════════════════

    /// 2026-08-10: Widen a narrow loop counter to i64 for the bound comparison.
    /// The loop bound is always i64 (emit_countable_load_bound); a counter whose
    /// %State slot is `i{int_bits}` (i32 on wasm32) must be sext'd to i64 before
    /// `icmp slt/sgt i64`. Mirrors emit_countable_main's `counter_ty != "i64"`
    /// arm. x86_64 (counter_ty == i64) returns the counter unchanged.
    fn narrow_counter_for_bound(
        &mut self,
        out: &mut String,
        prefix: &str,
        counter_ty: &str,
        counter_name: &str,
    ) -> String {
        if counter_ty != "i64" {
            let w = self.fun.next_reg_with_prefix(prefix);
            writeln!(out, "  {} = sext {} {} to i64", w, counter_ty, counter_name).ok();
            w
        } else {
            counter_name.to_string()
        }
    }

    /// Emit a pure counter fold: single `store i64` with the final counter
    /// value. No runtime loop. The body was fully precomputed at compile
    /// time within `--optimize-budget`.
    pub(crate) fn emit_folded_pure_counter(
        &mut self,
        out: &mut String,
        counter_idx: usize,
        total_value: i64,
    ) {
        let store_val = format!("{}", total_value);
        self.emit_state_store_i64_by_idx(out, "  ", counter_idx, &store_val);
    }

    // ═══════════════════════════════════════════════════════════════
    // Strategy 2: Folded Loop (Counter Phi, Pure)
    // ═══════════════════════════════════════════════════════════════

    /// Emit a folded loop with counter-only phi. When `use_phi=true`, the
    /// body is precomputed — only the counter phi and backedge are emitted.
    /// When `use_phi=false` with a body, the body statements are emitted
    /// inline with SSA registers.
    ///
    /// 2026-08-03 (loop-guard state-store fix): `counter_var` is the guard
    /// field's NAME. It is registered in `phi_field_regs` → the counter phi so
    /// body READS of the guard field resolve to the live per-iteration phi
    /// value (0,1,2,…) instead of a stale `%State` load (which always returned
    /// the initial 0). This mirrors emit_countable_main's PerFieldPhi mapping.
    pub(crate) fn emit_folded_loop(
        &mut self,
        out: &mut String,
        txn_name: &str,
        counter_idx: usize,
        total_idx: Option<usize>,
        total_const_name: Option<&str>,
        label_prefix: &str,
        use_phi: bool,
        body: Option<&[Statement]>,
        unroll_factor: usize,
        is_decreasing: bool,
        bound_literal: Option<i64>,
        counter_var: Option<&str>,
        watchdog: Option<&crate::ast::top::WatchdogSpec>,
    ) {
        let c0 = self.fun.txn_counter;
        // 2026-10-17 (readiness gate 1): a watchdog `within N ms` deadline
        // captures the loop-entry clock here (mirrors emit_countable_main's
        // cm_start). The gate itself sits between the bound check and the
        // body below.
        let wd_start = watchdog.filter(|w| w.deadline_ns.is_some()).map(|_| {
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
            s
        });
        let bound_reg = self.fun.next_reg_with_prefix("flb");
        self.emit_countable_load_bound(
            out,
            &bound_reg,
            total_idx,
            total_const_name,
            bound_literal,
            c0,
        );
        let (init_name, _) = self.emit_state_load_i64_by_idx(out, "  ", counter_idx);
        // 2026-09-07 (init-block phi predecessor fix): cite the block the
        // init load + `br` emit into (self.fun.cur_block, or "entry" when no
        // block-emitting init ran) as the header's init predecessor.
        let init_pred = self
            .fun
            .cur_block
            .clone()
            .unwrap_or_else(|| "entry".to_string());
        // 2026-07-18: Preallocate push targets before the loop body.
        // Collects all Assign(Ident, _) targets from the body and allocates
        // (bound + 2) * 8 bytes per target from the arena (or @malloc if
        // no arena active). This converts per-iteration push overhead from
        // O(N) malloc+memcpy to O(1) direct store.
        if let Some(stmts) = body {
            let mut push_targets: Vec<String> = Vec::new();
            crate::backend::llvm::collect_push_targets(stmts, &mut push_targets);
            push_targets.sort();
            push_targets.dedup();
            if !push_targets.is_empty() {
                self.emit_prealloc_for_targets(out, "  ", &push_targets, &bound_reg);
            }
        }
        // 2026-07-17: Pre-generate backedge register name (forward reference
        // from phi header to latch definition — valid in LLVM IR).
        let next = self.fun.next_reg_with_prefix("fln");
        let exit_label = format!("{}.end", label_prefix);
        writeln!(out, "  br label %{}.header", label_prefix).ok();
        writeln!(out, "{}.header:", label_prefix).ok();
        let counter_name = self.fun.next_reg_with_prefix("flc");
        let done_reg = self.fun.next_reg_with_prefix("fld");
        // 2026-08-10: the counter phi uses the field's actual LLVM type
        // (i{int_bits} for flexible Int on wasm32). The bound is always i64;
        // a narrow counter is sext'd to i64 for the comparison (mirrors
        // emit_countable_main's counter_ty != "i64" arm).
        let counter_ty = self
            .ctx
            .field_types
            .get(counter_idx)
            .cloned()
            .unwrap_or_else(|| "i64".to_string());
        if is_decreasing {
            writeln!(
                out,
                "  {} = phi {} [ {}, %{} ], [ {}, %{}.latch ]",
                counter_name, counter_ty, init_name, init_pred, next, label_prefix
            )
            .ok();
            // 2026-07-17: Fixed comparison direction. For decreasing counters we
            // want `counter > 0` (continue while still above the bound), not
            // `counter < bound` (which would exit immediately for decreasing).
            let cmp = self.narrow_counter_for_bound(out, "flc", &counter_ty, &counter_name);
            writeln!(out, "  {} = icmp sgt i64 {}, {}", done_reg, cmp, bound_reg).ok();
        } else {
            writeln!(
                out,
                "  {} = phi {} [ {}, %{} ], [ {}, %{}.latch ]",
                counter_name, counter_ty, init_name, init_pred, next, label_prefix
            )
            .ok();
            // 2026-07-17: Fixed comparison direction. For increasing counters we
            // want `counter < bound` (continue while below the bound), not
            // `counter > bound` (which would exit immediately).
            let cmp = self.narrow_counter_for_bound(out, "flc", &counter_ty, &counter_name);
            writeln!(out, "  {} = icmp slt i64 {}, {}", done_reg, cmp, bound_reg).ok();
        }
        // 2026-10-17 (readiness gate 1): the watchdog liveness gate —
        // previously this engine dropped the contract silently (BUGS.md).
        // Continue while ?[cond] (+ cycles/deadline bounds) holds; on false
        // fire the handler and exit. The gate's hold label IS the body label.
        if let Some(wd) = watchdog {
            writeln!(
                out,
                "  br i1 {}, label %{}.wd, label %{}",
                done_reg, label_prefix, exit_label
            )
            .ok();
            writeln!(out, "{}.wd:", label_prefix).ok();
            self.fun.cur_block = Some(format!("{}.wd", label_prefix));
            // 2026-10-17: the gate's condition reads the counter — resolve it
            // to the LIVE PHI, not the stale %State slot (which is stored once,
            // after the loop). Without this the gate compares 0 forever and
            // never fires (the body's phi registration happens below).
            if let Some(cv) = counter_var {
                self.fun
                    .phi_field_regs
                    .insert(cv.to_string(), counter_name.clone());
            }
            let hold_body = format!("{}.body", label_prefix);
            let g = crate::backend::llvm::WatchdogGateLabels {
                counter_reg: Some(&counter_name),
                start_reg: wd_start.as_deref(),
                hold_label: &hold_body,
                exit_label: &exit_label,
            };
            self.emit_watchdog_gate(out, "  ", wd, &g);
        } else {
            writeln!(
                out,
                "  br i1 {}, label %{}.body, label %{}",
                done_reg, label_prefix, exit_label
            )
            .ok();
            writeln!(out, "{}.body:", label_prefix).ok();
        }

        // 2026-08-03 (loop-guard state-store fix): register the guard field →
        // counter phi so body reads of `count` resolve to the live phi value,
        // not a stale %State load. Without this, a `println!(count)` in the
        // body prints 0 every iteration (the %State slot is only stored once,
        // after the loop). Cleared before body emission, mirrors
        // emit_countable_main.
        self.fun.phi_field_regs.clear();
        self.fun.backedge_field_regs.clear();
        if let Some(cv) = counter_var {
            self.fun
                .phi_field_regs
                .insert(cv.to_string(), counter_name.clone());
            self.fun
                .backedge_field_regs
                .insert(cv.to_string(), next.clone());
        }

        if use_phi {
            // Pure phi — no body emission, counter only
        } else if let Some(stmts) = body {
            let write_set: HashSet<String> = HashSet::new();
            let mut hoisted = Vec::new();
            self.emit_countable_body(out, stmts, &write_set, &mut hoisted);
        } else {
            writeln!(out, "  call void @txn_{}(ptr %state)", txn_name).ok();
        }

        writeln!(out, "  br label %{}.latch", label_prefix).ok();
        writeln!(out, "{}.latch:", label_prefix).ok();
        if is_decreasing {
            writeln!(
                out,
                "  {} = sub nuw nsw {} {}, 1",
                next, counter_ty, counter_name
            )
            .ok();
        } else {
            writeln!(
                out,
                "  {} = add nuw nsw {} {}, 1",
                next, counter_ty, counter_name
            )
            .ok();
        }
        let disable_fold = body.map_or(false, |b| self.loop_has_observable(b));
        if let Some(b) = body {}
        emit_loop_metadata(
            out,
            "  ",
            &format!("{}.header", label_prefix),
            &mut self.ctx.metadata_counter,
            &mut self.ctx.pending_metadata,
            disable_fold,
        );
        writeln!(out, "{}:", exit_label).ok();
        // 2026-08-09 (Phase 10): a folded loop exit runs registered defers.
        self.flush_defer_cleanup(out, "  ");
        self.emit_state_store_i64_by_idx(out, "  ", counter_idx, &counter_name);
    }

    /// Emit a folded loop wrapped in a main() function.
    /// For pure bodies with a known bound: counter-phi loop that stores
    /// the final counter value and returns.
    pub(crate) fn emit_folded_main(
        &mut self,
        out: &mut String,
        txn_name: &str,
        counter_idx: usize,
        total_idx: Option<usize>,
        total_const_name: Option<&str>,
        bound_literal: Option<i64>,
        use_phi: bool,
        body: Option<&[Statement]>,
        counter_var: Option<&str>,
        watchdog: Option<&crate::ast::top::WatchdogSpec>,
    ) {
        self.emit_main_header(out, "#0", true);
        self.emit_state_base(out);
        self.emit_inline_init_stores(out, "%state");
        self.emit_folded_loop(
            out,
            txn_name,
            counter_idx,
            total_idx,
            total_const_name,
            ".fmain",
            use_phi,
            body,
            1,
            false,
            bound_literal,
            counter_var,
            watchdog,
        );
        // 2026-09-11 (buffered stdout): flush the stdlib buffer before main
        // returns — the tail bytes reach the fd. Gated: bare/no-stdlib
        // programs have no stdout_flush and get neither call nor declare.
        self.emit_stdout_flush_tail(out);
        writeln!(out, "  ret i32 0").ok();
        writeln!(out, "}}").ok();
        writeln!(out).ok();
    }

    // 2026-07-29: emit_folded_memory_main and emit_while_main removed — dead code
    // after Phase 4 dispatch simplification. PerFieldPhi (emit_countable_main)
    // handles all cases with better SROA characteristics.

    // ═══════════════════════════════════════════════════════════════
    // Strategy 3: Hybrid Countable Loop (EmitHybridCounterPhi)
    // ═══════════════════════════════════════════════════════════════

    /// Configuration for batch-loop mode.
    /// When set, the loop is split into an outer structural loop and an inner
    /// pure-compute loop. The inner loop runs for `batch_size` iterations without
    /// any branch guards, enabling LLVM's if-conversion. The outer loop handles
    /// the guard checks (prints, termination) between batches.
    /// Emit a countable main() with per-field phi nodes (EmitPerFieldPhi/EmitHybridCounterPhi).
    ///
    /// 2026-07-17: Each state field in write_set gets its own phi node in
    /// the loop header. The body reads from phi registers and writes to
    /// pending_phi_backedge. The latch computes the backedge value for each
    /// field (identity for unwritten, written value for modified).
    ///
    /// Path A (no post-loop hoists): Zero stores in the hot loop body — phi
    /// registers carry all values. Enables LLVM SROA to decompose the loop
    /// into closed-SSA form.
    ///
    /// Path B (post-loop hoists exist): GEP+store emitted for fields the
    /// done: block reads. Ensures hoisted post-loop prints see final values.
    ///
    /// 2026-07-29: Batch mode (batch_info is Some) emits a nested loop
    /// structure with two levels of phi nodes. The outer phis track values
    /// across batches; the inner phis track values within a single batch.
    /// The inner loop has no branches or function calls, enabling LLVM's
    /// if-conversion.
    ///
    /// 2026-07-13: Extracted into a single function with max 2-level
    /// nesting. Loop setup, body, and latch are delegated to helpers.
    pub(crate) fn emit_countable_main(
        &mut self,
        out: &mut String,
        txn_name: &str,
        counter_idx: usize,
        total_idx: Option<usize>,
        total_const_name: Option<&str>,
        bound_literal: Option<i64>,
        body: &[Statement],
        write_set: &HashSet<String>,
        is_decreasing: bool,
        counter_var: Option<&str>,
        watchdog: Option<&crate::ast::top::WatchdogSpec>,
    ) {
        self.emit_countable_loop_wrapped(
            out,
            txn_name,
            counter_idx,
            total_idx,
            total_const_name,
            bound_literal,
            body,
            write_set,
            is_decreasing,
            counter_var,
            watchdog,
            true,
        );
    }

    /// The PerFieldPhi countdown loop, emitted as the whole `main()` (the
    /// single-node fold) or inside a `define void @txn_<name>(ptr %state)`
    /// function (2026-08-16, multi-node internal fold — Direction 3). In txn
    /// mode the caller has already emitted the function header and `%state` is
    /// the parameter; the main mode emits the header, alloca, and init stores.
    pub(crate) fn emit_countable_loop_wrapped(
        &mut self,
        out: &mut String,
        txn_name: &str,
        counter_idx: usize,
        total_idx: Option<usize>,
        total_const_name: Option<&str>,
        bound_literal: Option<i64>,
        body: &[Statement],
        write_set: &HashSet<String>,
        is_decreasing: bool,
        counter_var: Option<&str>,
        watchdog: Option<&crate::ast::top::WatchdogSpec>,
        is_main: bool,
    ) {
        let saved_term_publication = self.fun.counted_txn_term_publication;
        self.fun.counted_txn_term_publication = !is_main;
        if is_main {
            self.emit_main_header(out, "#0", true);
            self.emit_state_base(out);
            self.emit_inline_init_stores(out, "%state");
            // 2026-09-07 (init-block phi predecessor fix): a state field's
            // `op Init` may emit blocks (HashMap.init's match). In MAIN mode
            // the loop header's single predecessor is `entry` (reached by a
            // plain `br`), so reset the stale block — the init has already
            // stored its result to state. In TXN mode (is_main=false) the
            // caller's cur_block is the loop's true predecessor and is kept.
            self.fun.cur_block = None;
        }
        // 2026-08-13 (reactor fix): buffer the loop construction so the
        // deferred struct-literal allocas can be flushed into the PREHEADER
        // (before the loop). An alloca inside a loop body makes clang -O3 peel
        // the loop and emit a bogus exit assumption — reactive nodes with
        // struct-typed state slots fired exactly once.
        let mut loop_buf = String::new();
        {
            let out = &mut loop_buf;
            let c0 = self.fun.txn_counter;
            let bound_reg = self.fun.next_reg_with_prefix("cmb");
            self.emit_countable_load_bound(
                out,
                &bound_reg,
                total_idx,
                total_const_name,
                bound_literal,
                c0,
            );
            let (init_name, _) = self.emit_state_load_i64_by_idx(out, "  ", counter_idx);

            // 2026-07-17: Pre-load all field initial values from state for per-field phis.
            // Sort deterministically to avoid HashMap iteration non-determinism.
            let mut sorted_fields: Vec<&String> = write_set.iter().collect();
            sorted_fields.sort();
            let mut phi_field_init: HashMap<String, String> = HashMap::new();
            for fname in &sorted_fields {
                let idx = match self.ctx.field_index_map.get(fname.as_str()) {
                    Some(&i) => i,
                    None => continue,
                };
                let (init_f, _) = self.emit_state_load_i64_by_idx(out, "  ", idx);
                phi_field_init.insert((*fname).clone(), init_f);
            }
            // 2026-09-07 (init-block phi predecessor fix): the init loads emit
            // into self.fun.cur_block — the block the loop `br` targets. When a
            // state field's `op Init` emits blocks (HashMap.init's match), that
            // is the match's .match_end_N, not entry. Cite it in the header phis.
            // Falls back to "entry" when no block-emitting init ran (byte-identical
            // IR).
            let init_pred = self
                .fun
                .cur_block
                .clone()
                .unwrap_or_else(|| "entry".to_string());

            // 2026-07-29: Clear vector phi state — disabled inside emit_countable_main.
            // The dispatch-level detection in mod.rs still checks for vector phi groups,
            // but the actual emission is deferred until the vector phi infrastructure
            // handles all edge cases (duplicate fields, let-binding groups, power-of-2
            // widths, backedge register naming conflicts).
            self.fun.active_vector_groups.clear();
            self.fun.field_to_phi.clear();
            self.fun.field_to_lane.clear();
            self.fun.vector_phi_current.clear();

            // 2026-07-17: Pre-generate backedge register names for per-field phis
            // (forward reference from header phi to latch definition).
            let next = self.fun.next_reg_with_prefix("cmn");
            let mut be_field_regs: HashMap<String, String> = HashMap::new();
            for fname in &sorted_fields {
                let be_f = self.fun.next_reg_with_prefix("pbf");
                be_field_regs.insert((*fname).clone(), be_f);
            }

            let exit_label = format!(".cm_end_{}", self.fun.txn_counter);
            self.fun.txn_counter += 1;
            // 2026-08-01 (D2): a `within N ms` deadline captures the monotonic
            // clock at loop entry; the .cmwd_ check fires when the elapsed time
            // exceeds the deadline even if the liveliness condition still holds.
            let cm_start = if let Some(wd) = watchdog {
                if wd.deadline_ns.is_some() {
                    let s = self.fun.gen_reg();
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
                    writeln!(out, "  {} = call i64 @{}({})", s, nsym, nst).ok();
                    Some(s)
                } else {
                    None
                }
            } else {
                None
            };
            writeln!(out, "  br label %.cm_header").ok();
            writeln!(out, ".cm_header:").ok();
            let counter_name = self.fun.next_reg_with_prefix("cmc");
            let done_reg = self.fun.next_reg_with_prefix("cmd");

            // Counter phi — use the field's native LLVM type from field_types.
            let counter_ty = self
                .ctx
                .field_types
                .get(counter_idx)
                .cloned()
                .unwrap_or_else(|| "i64".to_string());
            if is_decreasing {
                writeln!(
                    out,
                    "  {} = phi {} [ {}, %{} ], [ {}, %.cm_latch ]",
                    counter_name, counter_ty, init_name, init_pred, next
                )
                .ok();
            } else {
                writeln!(
                    out,
                    "  {} = phi {} [ {}, %{} ], [ {}, %.cm_latch ]",
                    counter_name, counter_ty, init_name, init_pred, next
                )
                .ok();
            }

            // 2026-07-17: Per-field phi nodes — one per written field.
            // 2026-07-26: Phi type is read from field_types to match the native
            // LLVM type stored by push_field_type (float/double for Float types,
            // iN for exact ints, i64 for flexible Int and everything else).
            self.fun.phi_field_regs.clear();
            self.fun.backedge_field_regs.clear();

            for fname in &sorted_fields {
                // Check if this field duplicates the counter variable
                if let Some(cv) = counter_var {
                    if fname.as_str() == cv {
                        self.fun
                            .phi_field_regs
                            .insert((*fname).clone(), counter_name.clone());
                        self.fun
                            .backedge_field_regs
                            .insert((*fname).clone(), next.clone());
                        continue;
                    }
                }
                let phi_f = self.fun.next_reg_with_prefix("ppf");
                let be_f = be_field_regs
                    .get(fname.as_str())
                    .cloned()
                    .unwrap_or_else(|| format!("%be_{}", fname));
                let init_f = phi_field_init
                    .get(fname.as_str())
                    .cloned()
                    .unwrap_or_else(|| "0".to_string());
                let phi_ty = self
                    .ctx
                    .field_index_map
                    .get(fname.as_str())
                    .and_then(|idx| self.ctx.field_types.get(*idx))
                    .cloned()
                    .unwrap_or_else(|| "i64".to_string());
                writeln!(
                    out,
                    "  {} = phi {} [ {}, %{} ], [ {}, %.cm_latch ]",
                    phi_f, phi_ty, init_f, init_pred, be_f
                )
                .ok();
                self.fun.phi_field_regs.insert((*fname).clone(), phi_f);
                self.fun.backedge_field_regs.insert((*fname).clone(), be_f);
            }

            // 2026-07-17: Exit check. For increasing counters we want
            // `counter < bound` (continue while below the bound); for decreasing
            // counters we want `counter > 0` (continue while above the bound).
            // The br branches to .cm_body if done_reg is true.
            // 2026-07-26: Counter may be narrower than 64 (native int width from
            // field_types). sext to i64 for comparison with bound (always i64).
            let cmp_counter = if counter_ty != "i64" {
                let w = self.fun.next_reg_with_prefix("cmw");
                writeln!(out, "  {} = sext {} {} to i64", w, counter_ty, counter_name).ok();
                w
            } else {
                counter_name.clone()
            };
            if is_decreasing {
                writeln!(
                    out,
                    "  {} = icmp sgt i64 {}, {}",
                    done_reg, cmp_counter, bound_reg
                )
                .ok();
            } else {
                writeln!(
                    out,
                    "  {} = icmp slt i64 {}, {}",
                    done_reg, cmp_counter, bound_reg
                )
                .ok();
            }
            // 2026-08-01 (C2/C3): liveliness watchdog for the memory-counter loop —
            // continue while `?[condition]` holds; on false, fire the handler with
            // the last computed value and exit (mirrors the countdown path).
            if let Some(wd) = watchdog {
                writeln!(
                    out,
                    "  br i1 {}, label %.cmwd_{}, label %{}",
                    done_reg, self.fun.txn_counter, exit_label
                )
                .ok();
                let wd_c0 = self.fun.txn_counter;
                self.fun.txn_counter += 1;
                writeln!(out, ".cmwd_{}:", wd_c0).ok();
                self.fun.cur_block = Some(format!(".cmwd_{}", wd_c0));
                let cond_reg = self.emit_expr(out, &wd.condition, "  ");
                let bool_reg = self.as_bool_reg(out, "  ", &cond_reg);
                // 2026-08-01 (D2): the `within N` deadline (mirrors the countdown
                // path). Continue = cond AND counter < N AND Now#() - start < N.
                let mut continue_cond = bool_reg;
                if let Some(cyc) = wd.cycles_bound {
                    let exp = self.fun.gen_reg();
                    writeln!(
                        out,
                        "  {} = icmp slt i64 {}, {}",
                        exp, counter_name, cyc as i64
                    )
                    .ok();
                    let andr = self.fun.gen_reg();
                    writeln!(out, "  {} = and i1 {}, {}", andr, continue_cond, exp).ok();
                    continue_cond = andr;
                }
                if let Some(secs) = wd.deadline_ns {
                    if let Some(start) = &cm_start {
                        let now = self.fun.gen_reg();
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
                        writeln!(out, "  {} = call i64 @{}({})", now, nsym, nst).ok();
                        let el = self.fun.gen_reg();
                        writeln!(out, "  {} = sub i64 {}, {}", el, now, start).ok();
                        let db = self.fun.gen_reg();
                        writeln!(out, "  {} = add i64 0, {}", db, secs as i64).ok();
                        let exp = self.fun.gen_reg();
                        writeln!(out, "  {} = icmp slt i64 {}, {}", exp, el, db).ok();
                        let andr = self.fun.gen_reg();
                        writeln!(out, "  {} = and i1 {}, {}", andr, continue_cond, exp).ok();
                        continue_cond = andr;
                    }
                }
                writeln!(
                    out,
                    "  br i1 {}, label %.cm_body, label %.cmwdf_{}",
                    continue_cond, wd_c0
                )
                .ok();
                writeln!(out, ".cmwdf_{}:", wd_c0).ok();
                self.fun.cur_block = Some(format!(".cmwdf_{}", wd_c0));
                if let Some(on_fire) = &wd.on_fire {
                    let call_reg = self.fun.gen_reg();
                    let args: Vec<crate::ast::Expr> = match &on_fire.arg {
                        Some(name) => vec![crate::ast::Expr::Identifier(name.clone())],
                        None => Vec::new(),
                    };
                    self.emit_user_call(out, &call_reg, &on_fire.handler, &args, "  ");
                } else if wd.is_required {
                    // 2026-09-10 (Family I): pure-Briev defn takes the hidden %state and
                    // returns i64 (defns cannot be void).
                    // Ask the callee: `watchdog_fail()` is stateless, so a
                    // hardcoded `ptr %state` is an argument it never declared.
                    let wd_state = self.ctx.state_prefix("watchdog_fail");
                    writeln!(out, "  call i64 @watchdog_fail({wd_state})").ok();
                }
                writeln!(out, "  br label %{}", exit_label).ok();
            } else {
                writeln!(
                    out,
                    "  br i1 {}, label %.cm_body, label %{}",
                    done_reg, exit_label
                )
                .ok();
            }
            writeln!(out, ".cm_body:").ok();
            // 2026-08-22 (two-guard fix): the header ALWAYS branches here — the
            // body starts unterminated regardless of what a PREVIOUS emission
            // region left behind (a stale `terminated` skipped my guard blocks'
            // fall-through branch and produced empty predecessor blocks).
            self.fun.terminated = false;
            self.fun.cur_block = Some(".cm_body".to_string());
            // 2026-11-18 (D1 investigation): this path pre-declares NOTHING —
            // `collect_reassigned_lets` has two call sites (ssa.rs, emit_toplevel.rs)
            // and neither is here. Before deciding how a reassigned local gets its
            // slot, print what the body actually contains at this point: an expanded
            // `let`/`foreach` pair (case a: some emitter ignores the declared type) or
            // one invocation-shaped statement whose expansion happens later (case b).
            if std::env::var_os("BRIEV_DBG_BODY").is_some() {
                let kinds: Vec<String> = body
                    .iter()
                    .map(|st| {
                        let text = crate::backend::spirv::stmt_excerpt(st);
                        format!(
                            "{}[{}]",
                            statement_kind(st),
                            text.chars().take(48).collect::<String>()
                        )
                    })
                    .collect();
                eprintln!(
                    "[cm_body] {} statement(s): {}",
                    kinds.len(),
                    kinds.join(" | ")
                );
            }

            // 2026-07-17: Initialize pending_phi_backedge with identity values.
            // Body writes will overwrite entries for modified fields.
            self.fun.pending_phi_backedge.clear();
            for fname in &sorted_fields {
                if let Some(phi_f) = self.fun.phi_field_regs.get(fname.as_str()) {
                    self.fun
                        .pending_phi_backedge
                        .insert((*fname).clone(), phi_f.clone());
                }
            }

            // 2026-07-17: Path B (stores in body) for post-loop hoisted prints.
            // 2026-07-21: Also enabled by dispatch when phi-capped fields need stores
            // (float_math_nonzero p22 fix). Use OR to preserve pre-existing value.
            if !self.fun.pending_post_hoist.is_empty() {
                self.fun.needs_state_stores_in_body = true;
                self.collect_swan_song_locals();
            }

            // 2026-07-17: pending_post_hoist (provided by the frontend swan-song
            // hoist, analysis/swan_song.rs) is emitted AFTER the loop closes, not
            // inside the body. The hoisted swan song reads final accumulator values
            // from %State (stored by Path B — needs_state_stores_in_body). Clone to
            // satisfy borrow checker (self.emit_expr needs &mut self;
            // pending_post_hoist is behind &self.fun).
            let hoist = self.fun.pending_post_hoist.clone();
            let mut empty = Vec::new();
            // 2026-08-13 (reactor fix): defer struct-literal allocas in the loop
            // body so they flush to the loop PREHEADER (emit_countable_main's
            // trailing flush) — an in-loop alloca makes clang -O3 peel the loop.
            self.fun.defer_struct_allocas = true;
            self.emit_countable_body(out, body, write_set, &mut empty);
            self.fun.defer_struct_allocas = false;
            writeln!(out, "  br label %.cm_latch").ok();
            writeln!(out, ".cm_latch:").ok();
            // 2026-07-26: Counter increment uses the field's native type, not i64.
            if is_decreasing {
                writeln!(
                    out,
                    "  {} = sub nuw nsw {} {}, 1",
                    next, counter_ty, counter_name
                )
                .ok();
            } else {
                writeln!(
                    out,
                    "  {} = add nuw nsw {} {}, 1",
                    next, counter_ty, counter_name
                )
                .ok();
            }

            // 2026-07-17: Per-field scalar backedges. Modified fields use the written value;
            // unwritten fields use identity (phi self-ref). LLVM peephole eliminates
            // the `add i64 0, %val` copy in both cases.
            // 2026-07-21: Skip the counter variable — its backedge is already the
            // latch increment (next). Creating another identity would redefine next.
            // For float fields, the backedge value is already the native float type
            // (skip adapt_to_i64), so the identity would be a type mismatch.
            for fname in sorted_fields
                .iter()
                .filter(|f| counter_var.map_or(true, |cv| f.as_str() != cv))
            {
                if let Some(be_f) = self.fun.backedge_field_regs.get(fname.as_str()) {
                    let val = self
                        .fun
                        .pending_phi_backedge
                        .get(fname.as_str())
                        .cloned()
                        .unwrap_or_else(|| {
                            self.fun
                                .phi_field_regs
                                .get(fname.as_str())
                                .cloned()
                                .unwrap_or_else(|| "0".to_string())
                        });
                    // Check if this field is a float type — skip i64 identity
                    let field_ty = self
                        .ctx
                        .field_index_map
                        .get(fname.as_str())
                        .and_then(|idx| self.ctx.field_types.get(*idx))
                        .cloned()
                        .unwrap_or_else(|| "i64".to_string());
                    // 2026-07-26: The backedge identity must match the phi type.
                    emit_carry_copy(out, &be_f, &field_ty, &val);
                }
            }

            let disable_fold = self.loop_has_observable(body);
            emit_loop_metadata(
                out,
                "  ",
                ".cm_header",
                &mut self.ctx.metadata_counter,
                &mut self.ctx.pending_metadata,
                disable_fold,
            );
            writeln!(out, "{}:", exit_label).ok();
            // Publish machine-carried fields before any hoisted post-loop read
            // clears the header-phi map. The header phis dominate this exit and
            // hold the final values after the last backedge; a later reactor
            // transaction reads them from %State. Loop-local Phis stay in
            // registers unless a post-loop hoist needs them.
            let exit_values: Vec<(String, String)> = sorted_fields
                .iter()
                .filter(|fname| counter_var.map_or(true, |cv| fname.as_str() != cv))
                .filter(|fname| self.loop_field_needs_exit_store(fname.as_str()))
                .filter_map(|fname| {
                    self.fun
                        .phi_field_regs
                        .get(fname.as_str())
                        .map(|value| ((*fname).clone(), value.clone()))
                })
                .collect();
            for (fname, value) in exit_values {
                if let Some(&idx) = self.ctx.field_index_map.get(fname.as_str()) {
                    self.emit_state_store_i64_by_idx(out, "  ", idx, &value);
                }
            }
            // 2026-07-17: Emit hoisted post-loop prints (swan song) AFTER the loop
            // closes, so they read the final accumulator values from %State. The
            // guard condition was removed by the frontend swan-song hoist
            // (analysis/swan_song.rs); at this point the loop postcondition
            // guarantees it holds.
            // Clear the float cache to prevent reusing fpext registers from the
            // loop body (which may be defined in non-dominating conditional blocks
            // like periodic prints). Without this, the swan song reuses a register
            // defined inside a conditional that never fires for small BOUND values,
            // producing 0.0 from LLVM's undefined value handling — nbody_newton bug.
            self.fun.reg_float_cache.clear();
            // 2026-07-19: Clear last-value temps before hoisted post-loop prints.
            // Without this, identifier resolution uses SSA registers from the loop
            // body which don't dominate the exit block — SSA dominance violation.
            // The hoisted prints must resolve via phi registers or %State loads.
            self.fun.last_val_temps.clear();
            self.fun.last_val_types.clear();
            // 2026-09-07 (swan-song dominance fix): clear the loop SSA maps too.
            // pending_phi_backedge carries body-defined registers (assigns and
            // guard merges register their written value there), phi_field_regs
            // carries the header phis. A body register referenced from the exit
            // block is invalid on the zero-trip path (dominance violation —
            // async-events/nbody_newton), and a header phi holds the pre-loop
            // value there while the watchdog path can exit early. Post-loop field
            // reads must be %State loads: the body stored final values via Path B
            // (needs_state_stores_in_body is set whenever a hoist is pending, see
            // the body prologue). Same rationale as the two clears above — the
            // exit block is outside the loop's SSA domain.
            self.fun.pending_phi_backedge.clear();
            self.fun.phi_field_regs.clear();
            let hoist = self.fun.pending_post_hoist.clone();
            self.emit_hoisted_post_loop_prints(out, &hoist);
            self.emit_state_store_i64_by_idx(out, "  ", counter_idx, &counter_name);
            // 2026-08-06 (Phase 9): garbage scheduling for the PerFieldPhi
            // countable-loop path — free the fields the scheduler PROVED this txn
            // is the last consumer of, AFTER the loop closes (the loop-exit block,
            // so a free never fires inside a body that iterates again). Mirrors the
            // countdown + non-loop paths.
            if let Some(fields) = self.ctx.global_free_after.get(txn_name).cloned() {
                self.emit_scheduled_frees(out, &fields);
            }
            if is_main {
                // 2026-09-11 (buffered stdout): flush the stdlib buffer before main
                // returns — the tail bytes reach the fd. Gated: bare/no-stdlib
                // programs have no stdout_flush and get neither call nor declare.
                self.emit_stdout_flush_tail(out);
                writeln!(out, "  ret i32 0").ok();
                writeln!(out, "}}").ok();
            } else {
                writeln!(out, "  ret void").ok();
                writeln!(out, "}}").ok();
            }
            writeln!(out).ok();
        }
        self.flush_pending_struct_allocas(out);
        out.push_str(&loop_buf);
        self.fun.counted_txn_term_publication = saved_term_publication;
    }

    /// 2026-11-10: successful terms bypass the counted loop's exit stores.
    /// Publish the current (post-assignment) carriers, including the counter,
    /// before returning to the reactor. Otherwise it sees the old counter and
    /// refires forever. Keep the SSA maps for the post-false sibling path;
    /// retire this hook when all folded exits share one materialization block.
    pub(crate) fn publish_counted_txn_term_state(&mut self, out: &mut String, indent: &str) {
        if !self.fun.counted_txn_term_publication {
            return;
        }
        let mut fields: Vec<_> = self.fun.pending_phi_backedge.clone().into_iter().collect();
        fields.sort_by(|a, b| a.0.cmp(&b.0));
        for (name, value) in fields {
            self.emit_state_store_i64(out, indent, &name, &value);
        }
    }

    // ── Garbage-scheduler free emission ───────────────────────────────

    /// 2026-08-06 (Phase 9): emit `rt_free` for each scheduled state
    /// field whose reactor-ordered last consumer is the enclosing fold. The
    /// handle is the field's STORED value (the ptrtoint of the allocation),
    /// loaded from %State — re-evaluating the initializer would re-malloc.
    /// Shared by the countdown, PerFieldPhi, and version-DAG fold paths.
    pub(crate) fn emit_scheduled_frees(&mut self, out: &mut String, fields: &[String]) {
        for f in fields {
            let Some(&fidx) = self.ctx.field_index_map.get(f) else {
                continue;
            };
            let (handle, _) = self.emit_state_load_i64_by_idx(out, "  ", fidx);
            let ptr = self.fun.gen_reg();
            writeln!(out, "  {} = inttoptr i64 {} to ptr", ptr, handle).ok();
            // 2026-09-10 (Family I): pure-Briev defn — hidden %state + i64 return.
            // Symbol branches on the defn (prelude world: rt_free; bare unit:
            // the C-fallback name, matching emit_toplevel's conditional
            // declare); the call shape stays the proven stateful one.
            // 2026-12-12: ask the ABI predicate, never hardcode the call shape.
            // `rt_free` is a stateless defn (`out defn rt_free(p: Int)`, body
            // `term 0;`) and `__briev_free` is declared `void @(ptr)` — so the
            // old line passed an extra `%state` AND claimed an i64 return for
            // both. The emitted-module check rejected it in benchmarks
            // ring_buffer, global_lifetime and hash_ops.
            if self.ctx.defn_params.contains_key("rt_free") {
                let st = if self.ctx.defn_takes_state("rt_free") {
                    "ptr %state, "
                } else {
                    ""
                };
                writeln!(out, "  call i64 @rt_free({st}ptr {ptr})").ok();
            } else {
                writeln!(out, "  call void @__briev_free(ptr {ptr})").ok();
            }
        }
    }

    pub(crate) fn emit_countable_countdown_main(
        &mut self,
        out: &mut String,
        txn_name: &str,
        counter_idx: usize,
        total_idx: Option<usize>,
        total_const_name: Option<&str>,
        bound_literal: Option<i64>,
        write_set: &HashSet<String>,
        counter_var: &str,
        batch: &crate::analysis::batch_shape::BatchShape,
        watchdog: Option<&crate::ast::top::WatchdogSpec>,
        free_after: &[String],
    ) {
        let batch_size = batch.batch_size as i64;
        self.emit_main_header(out, "#0", true);
        self.emit_state_base(out);
        self.emit_inline_init_stores(out, "%state");
        // 2026-09-07 (swan-song dominance fix): the post-hoist (.cde_ block)
        // reads body let-locals (e.g. hash_ops_idio's `sum`) whose SSA
        // registers live in .cdb_ and do NOT dominate .cde_ (a header
        // sibling). Route them through entry-block allocas — same mechanism
        // as PerFieldPhi and version-DAG.
        if !self.fun.pending_post_hoist.is_empty() {
            self.fun.needs_state_stores_in_body = true;
            self.collect_swan_song_locals();
        }
        let c0 = self.fun.txn_counter;
        self.fun.txn_counter += 1;
        let bound_reg = self.fun.next_reg_with_prefix("cdb");
        self.emit_countable_load_bound(
            out,
            &bound_reg,
            total_idx,
            total_const_name,
            bound_literal,
            c0,
        );

        // Pre-load initial values for the header phis.
        // 2026-07-31 (A4): aggregate (array) fields are excluded from phis —
        // they are memory-resident and accessed via the %State GEP path.
        let mut sorted_fields: Vec<&String> = write_set
            .iter()
            .filter(|f| !self.is_aggregate_field(f))
            .collect();
        sorted_fields.sort();
        let mut phi_field_init: HashMap<String, String> = HashMap::new();
        for fname in &sorted_fields {
            if let Some(&idx) = self.ctx.field_index_map.get(fname.as_str()) {
                let literal_init = if self.loop_field_is_phi(fname.as_str()) {
                    self.ctx
                        .field_initializers
                        .get(fname.as_str())
                        .and_then(|e| {
                            let field_ty = self.ctx.field_types.get(idx).cloned()?;
                            match e {
                                Some(crate::ast::Expr::Float(v)) => {
                                    Some(crate::backend::llvm::float_to_llvm_str(*v, &field_ty))
                                }
                                Some(crate::ast::Expr::Decimal(n)) => Some(n.to_string()),
                                Some(crate::ast::Expr::Bool(b)) => Some(
                                    // 2026-11-30 (issue #176): a Bool phi seed
                                    // is an integer constant (the field slot
                                    // is an integer, i8 for a Bool), never the
                                    // `true`/`false` keyword — share the
                                    // declaration rule.
                                    crate::backend::llvm::bool_literal_as_llvm_const(*b)
                                        .to_string(),
                                ),
                                _ => None,
                            }
                        })
                } else {
                    None
                };
                if let Some(v) = literal_init {
                    phi_field_init.insert((*fname).clone(), v);
                } else {
                    let (init_f, _) = self.emit_state_load_i64_by_idx(out, "  ", idx);
                    phi_field_init.insert((*fname).clone(), init_f);
                }
            }
        }
        let init_name = phi_field_init
            .get(counter_var)
            .cloned()
            .unwrap_or_else(|| "0".to_string());
        let counter_ty = self
            .ctx
            .field_types
            .get(counter_idx)
            .cloned()
            .unwrap_or_else(|| "i64".to_string());
        // 2026-09-07 (init-block phi predecessor fix): the init loads above
        // emit into self.fun.cur_block — the block the loop `br` targets.
        // When a state field's `op Init` body emits blocks (HashMap.init's
        // `match capacity`), cur_block is the match's `.match_end_N`, NOT
        // entry. The header's true predecessor is cur_block, so the phis
        // must cite it, not `%entry`. When no block-emitting init ran,
        // cur_block is None and init_pred falls back to "entry" (identical
        // IR to today).
        let init_pred = self
            .fun
            .cur_block
            .clone()
            .unwrap_or_else(|| "entry".to_string());

        // 2026-10-21 (effect-state-carry experiment): carry the plain effect
        // fields (stdout buffer/fill) through the outer loop as SSA values.
        // The print path still uses the globals; this only changes the loop's
        // liveness shape. A per-iteration identity store keeps the carried
        // values live without changing their value. Default-off; selected only
        // for direct-Float loops by BRIEV_DIAG_EFFECT_CARRY=1.
        let carry_store_mode = std::env::var("BRIEV_DIAG_EFFECT_CARRY").unwrap_or_default();
        let mut plain_carry: Vec<(String, String, String)> = Vec::new();
        if self.fun.effect_carry {
            let mut names: Vec<String> = self.ctx.plain_lets.iter().cloned().collect();
            names.sort();
            for name in names {
                let Some((ty, _)) = self.ctx.plain_global_types.get(&name) else {
                    continue;
                };
                let llvm_ty = self.plain_global_llvm_type(ty);
                if !matches!(llvm_ty.as_str(), "i64" | "i32" | "float" | "double" | "ptr") {
                    continue;
                }
                let init = self.fun.gen_reg();
                writeln!(out, "  {} = load {}, ptr @{}, align 8", init, llvm_ty, name).ok();
                plain_carry.push((name, llvm_ty, init));
            }
        }
        // 2026-08-01 (D2): a `within N ms` watchdog deadline captures the
        // monotonic clock at loop entry; the .cdw_ check fires when the
        // elapsed time exceeds the deadline even if the liveliness condition
        // still holds.
        let wd_start = if let Some(wd) = watchdog {
            if wd.deadline_ns.is_some() {
                let s = self.fun.gen_reg();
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
                writeln!(out, "  {} = call i64 @{}({})", s, nsym, nst).ok();
                Some(s)
            } else {
                None
            }
        } else {
            None
        };
        // 2026-09-07 (swan-song dominance fix): buffer the loop text so the
        // deferred swan-song-local allocas flush into the still-open ENTRY
        // block before the loop — same shape as the PerFieldPhi and
        // version-DAG folds. The body's let-bindings (e.g. hash_ops_idio's
        // `sum`) are read by the post-hoist; their SSA registers live in
        // .cdb_ and do not dominate .cde_ (a header sibling).
        let mut cd_buf = String::new();
        let real_out = out;
        {
            let out = &mut cd_buf;
            self.fun.defer_struct_allocas = true;
            writeln!(out, "  br label %.cd_{}", c0).ok();

            // ── Header ──────────────────────────────────────────────
            writeln!(out, ".cd_{}:", c0).ok();
            let c_counter = self.fun.next_reg_with_prefix("cdc");
            let c_next = self.fun.next_reg_with_prefix("cdn");
            let c_rem = self.fun.next_reg_with_prefix("cdr");
            let c_rem_latch = self.fun.next_reg_with_prefix("cdl");
            // 2026-09-07 (init-block phi predecessor fix): cite init_pred (the
            // block the init loads + `br` emit into) instead of hardcoded %entry.
            // init_pred == "entry" when no block-emitting init ran (byte-identical
            // IR); it is the match's .match_end_N when HashMap.init's match ran.
            writeln!(
                out,
                "  {} = phi {} [ {}, %{} ], [ {}, %.cdl_{} ]",
                c_counter, counter_ty, init_name, init_pred, c_next, c0
            )
            .ok();
            writeln!(
                out,
                "  {} = phi i64 [ {}, %{} ], [ {}, %.cdl_{} ]",
                c_rem, batch_size, init_pred, c_rem_latch, c0
            )
            .ok();

            self.fun.phi_field_regs.clear();
            self.fun.backedge_field_regs.clear();
            self.fun
                .phi_field_regs
                .insert(counter_var.to_string(), c_counter.clone());
            self.fun
                .backedge_field_regs
                .insert(counter_var.to_string(), c_next.clone());
            for fname in &sorted_fields {
                if fname.as_str() == counter_var {
                    continue;
                }
                let f_reg = self.fun.next_reg_with_prefix("cdf");
                let f_be = self.fun.next_reg_with_prefix("cbe");
                let init_f = phi_field_init
                    .get(fname.as_str())
                    .cloned()
                    .unwrap_or_else(|| "0".to_string());
                let phi_ty = self
                    .ctx
                    .field_index_map
                    .get(fname.as_str())
                    .and_then(|idx| self.ctx.field_types.get(*idx))
                    .cloned()
                    .unwrap_or_else(|| "i64".to_string());
                writeln!(
                    out,
                    "  {} = phi {} [ {}, %{} ], [ {}, %.cdl_{} ]",
                    f_reg, phi_ty, init_f, init_pred, f_be, c0
                )
                .ok();
                self.fun.phi_field_regs.insert((*fname).clone(), f_reg);
                self.fun.backedge_field_regs.insert((*fname).clone(), f_be);
            }

            // Effect-state-carry header phis (one per carried plain field). The
            // backedge names are filled by the latch below.
            let mut plain_header: HashMap<String, String> = HashMap::new();
            let mut plain_backedge: HashMap<String, String> = HashMap::new();
            for (name, ty, init) in &plain_carry {
                let phi = self.fun.next_reg_with_prefix("pef");
                let be = self.fun.next_reg_with_prefix("peb");
                writeln!(
                    out,
                    "  {} = phi {} [ {}, %{} ], [ {}, %.cdl_{} ]",
                    phi, ty, init, init_pred, be, c0
                )
                .ok();
                plain_header.insert(name.clone(), phi);
                plain_backedge.insert(name.clone(), be);
            }

            // Exit check — continue while count < bound.
            let cmp_counter = if counter_ty != "i64" {
                let w = self.fun.next_reg_with_prefix("cdw");
                writeln!(out, "  {} = sext {} {} to i64", w, counter_ty, c_counter).ok();
                w
            } else {
                c_counter.clone()
            };
            let done_reg = self.fun.next_reg_with_prefix("cdd");
            writeln!(
                out,
                "  {} = icmp slt i64 {}, {}",
                done_reg, cmp_counter, bound_reg
            )
            .ok();
            // 2026-08-01 (C2/C3): liveliness watchdog — the loop continues while
            // `?[condition]` holds; when it stops, fire the on-fire handler with
            // the last computed value and exit. The check sits between the header
            // and the body (per-iteration), branching to a cold `.wdf_` fire block.
            if let Some(wd) = watchdog {
                writeln!(
                    out,
                    "  br i1 {}, label %.cdw_{}, label %.cde_{}",
                    done_reg, c0, c0
                )
                .ok();
                writeln!(out, ".cdw_{}:", c0).ok();
                self.fun.cur_block = Some(format!(".cdw_{}", c0));
                let cond_reg = self.emit_expr(out, &wd.condition, "  ");
                let bool_reg = self.as_bool_reg(out, "  ", &cond_reg);
                // 2026-08-01 (D2): the `within N` deadline. The loop CONTINUES
                // while the liveliness condition holds AND no deadline has expired;
                // it FIRES when the condition stops holding OR a deadline expires:
                //   continue = cond AND counter < N  (cycles_bound)
                //             AND Now#() - start < N  (seconds_bound)
                //   cycles_bound: the loop counter reaching N.
                //   seconds_bound: Now#() - start >= N seconds (N * 1e9 ns).
                let mut continue_cond = bool_reg;
                if let Some(cyc) = wd.cycles_bound {
                    // !(counter >= N) = counter < N.
                    let exp = self.fun.gen_reg();
                    writeln!(
                        out,
                        "  {} = icmp slt i64 {}, {}",
                        exp, c_counter, cyc as i64
                    )
                    .ok();
                    let andr = self.fun.gen_reg();
                    writeln!(out, "  {} = and i1 {}, {}", andr, continue_cond, exp).ok();
                    continue_cond = andr;
                }
                if let Some(secs) = wd.deadline_ns {
                    if let Some(start) = &wd_start {
                        let now = self.fun.gen_reg();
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
                        writeln!(out, "  {} = call i64 @{}({})", now, nsym, nst).ok();
                        let el = self.fun.gen_reg();
                        writeln!(out, "  {} = sub i64 {}, {}", el, now, start).ok();
                        let db = self.fun.gen_reg();
                        writeln!(out, "  {} = add i64 0, {}", db, secs as i64).ok();
                        let exp = self.fun.gen_reg();
                        writeln!(out, "  {} = icmp slt i64 {}, {}", exp, el, db).ok();
                        let andr = self.fun.gen_reg();
                        writeln!(out, "  {} = and i1 {}, {}", andr, continue_cond, exp).ok();
                        continue_cond = andr;
                    }
                }
                writeln!(
                    out,
                    "  br i1 {}, label %.cdb_{}, label %.wdf_{}",
                    continue_cond, c0, c0
                )
                .ok();
                // ── Watchdog fired (COLD) ──────────────────────────
                writeln!(out, ".wdf_{}:", c0).ok();
                self.fun.cur_block = Some(format!(".wdf_{}", c0));
                if let Some(on_fire) = &wd.on_fire {
                    let call_reg = self.fun.gen_reg();
                    let args: Vec<crate::ast::Expr> = match &on_fire.arg {
                        Some(name) => vec![crate::ast::Expr::Identifier(name.clone())],
                        None => Vec::new(),
                    };
                    self.emit_user_call(out, &call_reg, &on_fire.handler, &args, "  ");
                } else if wd.is_required {
                    // Required watchdog with no handler: error exit (the Briev
                    // watchdog_fail defn — i64, stateful; core-usable purge fixed
                    // the old void @__watchdog_fail shape here).
                    // Ask the callee: `watchdog_fail()` is stateless, so a
                    // hardcoded `ptr %state` is an argument it never declared.
                    let wd_state = self.ctx.state_prefix("watchdog_fail");
                    writeln!(out, "  call i64 @watchdog_fail({wd_state})").ok();
                }
                writeln!(out, "  br label %.cde_{}", c0).ok();
            } else {
                writeln!(
                    out,
                    "  br i1 {}, label %.cdb_{}, label %.cde_{}",
                    done_reg, c0, c0
                )
                .ok();
            }

            // ── Body (ONE block) ────────────────────────────────────
            writeln!(out, ".cdb_{}:", c0).ok();
            self.fun.cur_block = Some(format!(".cdb_{}", c0));
            self.fun.pending_phi_backedge.clear();
            for fname in &sorted_fields {
                let init_val = self
                    .fun
                    .phi_field_regs
                    .get(fname.as_str())
                    .cloned()
                    .unwrap_or_else(|| "0".to_string());
                self.fun
                    .pending_phi_backedge
                    .insert((*fname).clone(), init_val.clone());
            }
            // 2026-11-03 (arena scope reset): the previous iteration's arena
            // allocations are proven dead at this boundary, so rewind the bump to
            // base — sound reuse, bounded memory, no per-allocation growth.
            if self.arena_ptr_idx.is_some()
                && self.arena_scope_reset_safe(&batch.inner_body, &batch.guard_body)
            {
                self.emit_arena_reset(out, "  ");
            }
            let mut empty = Vec::new();
            self.emit_countable_body(out, &batch.inner_body, write_set, &mut empty);
            // Countdown: remaining-- (loop-carried, independent of the counter).
            // 2026-08-01 (B): the rem/fire instructions land in the inner body's
            // FINAL block (cur_block) — an if-ended body leaves the emitter in the
            // if's merge block, so `.cdb_`'s terminator is the if's br. The latch
            // phis below use that block as the `.cdb_` predecessor.
            let body_final = self
                .fun
                .cur_block
                .clone()
                .unwrap_or_else(|| format!(".cdb_{}", c0));
            let c_rem_next = self.fun.next_reg_with_prefix("cdm");
            writeln!(out, "  {} = sub i64 {}, 1", c_rem_next, c_rem).ok();
            let fire = self.fun.next_reg_with_prefix("cdf");
            writeln!(out, "  {} = icmp eq i64 {}, 0", fire, c_rem_next).ok();
            writeln!(
                out,
                "  br i1 {}, label %.cdg_{}, label %.cdl_{}",
                fire, c0, c0
            )
            .ok();

            // Fields the guard WRITES (e.g. accumulator_flush's `sum = 0` reset)
            // need a latch phi merging the body's value (.cdb) with the guard's
            // (.cdg) — the guard's write register does not dominate the latch.
            // Print-only guards have an empty set and take the plain backedge path.
            let mut guard_writes: HashSet<String> = HashSet::new();
            for stmt in &batch.guard_body {
                if let Statement::Assign(lhs, _) = stmt {
                    if let Some(field_name) = lhs.as_var_name() {
                        if self.ctx.field_index_map.contains_key(field_name) {
                            guard_writes.insert(field_name.to_string());
                        }
                    }
                }
            }
            // Save the body's per-field values BEFORE the guard overwrites them, so
            // the latch's .cdb phi entry sees the body's compute.
            let body_backedges = self.fun.pending_phi_backedge.clone();

            // ── Guard (COLD — 1 in N iterations) ────────────────────
            // The io guard fires here (remaining == 0 is known true), so only the
            // guard BODY is emitted — no conditional branch structure, keeping
            // .cdl's predecessors exactly {.cdb, .cdg}. The body reads the header
            // phis (post-compute state); let-bindings referenced by the guard are
            // remapped to their stored state fields.
            writeln!(out, ".cdg_{}:", c0).ok();
            self.fun.cur_block = Some(format!(".cdg_{}", c0));
            let mut let_to_field: HashMap<String, String> = HashMap::new();
            for stmt in &batch.inner_body {
                if let Statement::Assign(lhs, Expr::Identifier(let_name)) = stmt {
                    if let Some(field_name) = lhs.as_var_name() {
                        // 2026-08-01 (A9b): a field-to-field assignment (`queue = count`,
                        // the `<-` push's lowered AST) is NOT a let-alias — `count` is a
                        // field, so the guard must keep reading the count field, not the
                        // queue. Only a genuine non-field local (`field = local`, the
                        // `sum = acc` hoist pattern) creates an alias.
                        if self.ctx.field_index_map.contains_key(field_name)
                            && !self.ctx.field_index_map.contains_key(let_name)
                        {
                            let_to_field.insert(let_name.clone(), field_name.to_string());
                        }
                    }
                }
            }
            let mut guard_body = batch.guard_body.clone();
            for s in &mut guard_body {
                crate::analysis::swan_song::remap_stmt_identifiers(s, &let_to_field);
            }

            // 2026-07-31: Do NOT clear last_val_temps here. The guard fires mid-loop
            // (before the latch), so the header phis still hold the PRE-body values;
            // the current iteration's computed state lives in last_val_temps (the
            // body's assigns, defined in .cdb which dominates .cdg). Clearing it
            // would make the guard print the previous iteration's state — the
            // 5M+1-compute bug (kalman printed 8.188e12 instead of 8.139e12).
            // 2026-08-01 (B): the rem reset is emitted BEFORE the guard body so it
            // is defined in .cdg_ and dominates the guard's control flow. A guard
            // body that ends in a `when` leaves the emitter in the when's
            // next_label; the latch br below lands there, and the latch phis use
            // cur_block (the final block) as the guard predecessor — hardcoding
            // .cdg_ broke the phi's predecessor set for when-ended guards.
            let rem_reset = self.fun.next_reg_with_prefix("cdz");
            writeln!(out, "  {} = add i64 0, {}", rem_reset, batch_size).ok();
            let mut empty2 = Vec::new();
            self.emit_countable_body(out, &guard_body, write_set, &mut empty2);
            // Reload the plain effect fields after the guard/print so the latch can
            // carry the updated stdout state into the next iteration.
            let mut plain_guard_next: HashMap<String, String> = HashMap::new();
            for (name, ty, _) in &plain_carry {
                let next = self.fun.gen_reg();
                writeln!(out, "  {} = load {}, ptr @{}, align 8", next, ty, name).ok();
                plain_guard_next.insert(name.clone(), next);
            }
            writeln!(out, "  br label %.cdl_{}", c0).ok();

            // ── Latch ──────────────────────────────────────────────
            // %rem_latch = phi [remaining-1, body], [N, guard]. All phis (rem +
            // guard-written fields) are grouped at the TOP of the block per LLVM
            // rules; non-phi backedges follow. The guard predecessor is the
            // guard's FINAL block (cur_block) — a when-ended guard branches to
            // .cdl_ from its next_label, not from .cdg_ itself.
            let guard_pred = self
                .fun
                .cur_block
                .clone()
                .unwrap_or_else(|| format!(".cdg_{}", c0));
            writeln!(out, ".cdl_{}:", c0).ok();
            writeln!(
                out,
                "  {} = phi i64 [ {}, %{} ], [ {}, %{} ]",
                c_rem_latch, c_rem_next, body_final, rem_reset, guard_pred
            )
            .ok();
            for fname in sorted_fields
                .iter()
                .filter(|f| f.as_str() != counter_var && guard_writes.contains(f.as_str()))
            {
                if let Some(be_f) = self.fun.backedge_field_regs.get(fname.as_str()) {
                    let field_ty = self
                        .ctx
                        .field_index_map
                        .get(fname.as_str())
                        .and_then(|idx| self.ctx.field_types.get(*idx))
                        .cloned()
                        .unwrap_or_else(|| "i64".to_string());
                    let body_val =
                        body_backedges
                            .get(fname.as_str())
                            .cloned()
                            .unwrap_or_else(|| {
                                self.fun
                                    .phi_field_regs
                                    .get(fname.as_str())
                                    .cloned()
                                    .unwrap_or_else(|| "0".to_string())
                            });
                    let guard_val = self
                        .fun
                        .pending_phi_backedge
                        .get(fname.as_str())
                        .cloned()
                        .unwrap_or_else(|| body_val.clone());
                    writeln!(
                        out,
                        "  {} = phi {} [ {}, %{} ], [ {}, %{} ]",
                        be_f, field_ty, body_val, body_final, guard_val, guard_pred
                    )
                    .ok();
                }
            }
            // Effect-state-carry latch phis: non-firing body keeps the header
            // value; the guard path carries the post-print reload. The identity
            // store keeps the value live into the next loop iteration.
            for (name, ty, _) in &plain_carry {
                let body_val = plain_header
                    .get(name)
                    .cloned()
                    .unwrap_or_else(|| "0".to_string());
                let guard_val = plain_guard_next
                    .get(name)
                    .cloned()
                    .unwrap_or_else(|| body_val.clone());
                let be = plain_backedge
                    .get(name)
                    .cloned()
                    .unwrap_or_else(|| self.fun.next_reg_with_prefix("peb"));
                writeln!(
                    out,
                    "  {} = phi {} [ {}, %{} ], [ {}, %{} ]",
                    be, ty, body_val, body_final, guard_val, guard_pred
                )
                .ok();
            }
            if carry_store_mode != "exit" {
                for (name, ty, _) in &plain_carry {
                    if let Some(be) = plain_backedge.get(name) {
                        writeln!(out, "  store {} {}, ptr @{}, align 8", ty, be, name).ok();
                    }
                }
            }
            // Counter increment (native width) — the counter's backedge.
            writeln!(
                out,
                "  {} = add nuw nsw {} {}, 1",
                c_next, counter_ty, c_counter
            )
            .ok();
            self.fun
                .pending_phi_backedge
                .insert(counter_var.to_string(), c_next.clone());
            // Non-guard-written field backedges (skip the counter — its backedge is
            // c_next above).
            for fname in sorted_fields
                .iter()
                .filter(|f| f.as_str() != counter_var && !guard_writes.contains(f.as_str()))
            {
                if let Some(be_f) = self.fun.backedge_field_regs.get(fname.as_str()) {
                    let val = self
                        .fun
                        .pending_phi_backedge
                        .get(fname.as_str())
                        .cloned()
                        .unwrap_or_else(|| {
                            self.fun
                                .phi_field_regs
                                .get(fname.as_str())
                                .cloned()
                                .unwrap_or_else(|| "0".to_string())
                        });
                    let field_ty = self
                        .ctx
                        .field_index_map
                        .get(fname.as_str())
                        .and_then(|idx| self.ctx.field_types.get(*idx))
                        .cloned()
                        .unwrap_or_else(|| "i64".to_string());
                    // The sweep countdown needs a foldable, bit-preserving rename.
                    emit_carry_copy(out, &be_f, &field_ty, &val);
                }
            }
            writeln!(out, "  br label %.cd_{}", c0).ok();

            // ── Done / Exit ─────────────────────────────────────────
            writeln!(out, ".cde_{}:", c0).ok();
            self.fun.reg_float_cache.clear();
            self.fun.last_val_temps.clear();
            self.fun.last_val_types.clear();
            // 2026-12-14: body updates cannot dominate the countdown exit.
            // End their scope before post-loop reads until block-local facts replace this map.
            self.fun.pending_phi_backedge.clear();
            // Store final phi values so a post-loop hoist can read them from
            // %State. 2026-10-20 (Local class): loop-local fields are unobservable
            // after the loop — leaving them register/SSA lets LLVM collapse
            // independent updates (the C shape) instead of treating every field
            // as an individually live state value.
            for fname in &sorted_fields {
                if !self.loop_field_needs_exit_store(fname.as_str()) {
                    continue;
                }
                let val = self
                    .fun
                    .phi_field_regs
                    .get(fname.as_str())
                    .cloned()
                    .unwrap_or_else(|| "0".to_string());
                if let Some(&idx) = self.ctx.field_index_map.get(fname.as_str()) {
                    self.emit_state_store_i64_by_idx(out, "  ", idx, &val);
                }
            }
            self.emit_countdown_effects(out, c0, &counter_ty, &c_counter, &init_name);
            // 2026-08-01 (D2): garbage scheduling — emit the `Free#` for each
            // heap-backed state field whose reactor-ordered last consumer is this
            // countdown transaction. The free fires exactly once, after the whole
            // loop completes (a per-iteration free would be a use-after-free). The
            // handle is the field's STORED value (the ptrtoint of the allocation),
            // loaded from %State — re-evaluating the initializer would re-malloc.
            // Routed through rt_free so the benchmark can assert frees ==
            // allocs (no leak).
            self.emit_scheduled_frees(out, free_after);
            if carry_store_mode == "exit" {
                for (name, ty, _) in &plain_carry {
                    if let Some(val) = plain_header.get(name) {
                        writeln!(out, "  store {} {}, ptr @{}, align 8", ty, val, name).ok();
                    }
                }
            }
            // 2026-09-11 (buffered stdout): flush the stdlib buffer before main
            // returns — the tail bytes reach the fd. Gated: bare/no-stdlib
            // programs have no stdout_flush and get neither call nor declare.
            self.emit_stdout_flush_tail(out);
            writeln!(out, "  ret i32 0").ok();
            writeln!(out, "}}").ok();
            writeln!(out).ok();
        }
        self.fun.defer_struct_allocas = false;
        self.flush_pending_struct_allocas(real_out);
        real_out.push_str(&cd_buf);
        let _ = txn_name;
    }

    // 2026-12-14: a zero-trip countdown never fired the node. Guard
    // its hoisted effects until the frontend proves a positive trip
    // count. Cleanup below must still run on both paths.
    fn emit_countdown_effects(
        &mut self,
        out: &mut String,
        c0: usize,
        counter_ty: &str,
        c_counter: &str,
        init_name: &str,
    ) {
        if self.fun.pending_post_hoist.is_empty() {
            return;
        }
        let ran = self.fun.gen_reg();
        let effects = format!(".cd_effects_{c0}");
        let cleanup = format!(".cd_cleanup_{c0}");
        writeln!(out, "  {ran} = icmp ne {counter_ty} {c_counter}, {init_name}").ok();
        writeln!(out, "  br i1 {ran}, label %{effects}, label %{cleanup}").ok();
        writeln!(out, "{effects}:").ok();
        self.fun.cur_block = Some(effects);
        self.fun.terminated = false;
        for group in &self.fun.pending_post_hoist.clone() {
            self.emit_countable_body(out, group, &HashSet::new(), &mut Vec::new());
        }
        if !self.fun.terminated {
            writeln!(out, "  br label %{cleanup}").ok();
        }
        writeln!(out, "{cleanup}:").ok();
        self.fun.cur_block = Some(cleanup);
        self.fun.terminated = false;
    }

    // ── Version-DAG Emission ─────────────────────────────────────────
    //
    // 2026-07-31: Emit the composite-node decomposition for a transaction
    // body containing ONE runtime `when` guard. The body is split at the
    // guard into [pre], [guard], [post] (see analysis/node_decompose.rs).
    // Two versions are emitted:
    //
    //   guard-absent loop:  [pre] → check predicate → [post] (self-terminating)
    //   guard-present block: [pre] → [guard] → [post] (fires when predicate holds)
    //
    // The guard predicate is evaluated BETWEEN [pre] and [post], at the split
    // point — this captures whether the guard observes the counter pre- or
    // post-increment naturally (no position scanning, no counter-name matching).
    //
    // Returns false if the body has no runtime guard or more than one — the
    // caller falls back to PerFieldPhi (emit_countable_main).
    //
    // See docs/plans/2026-07-30-flat-node-decomposition.md §11.

    /// 2026-09-07 (swan-song dominance fix): collect the let-local names the
    /// pending post-hoist reads. State fields and constants resolve at the
    /// emission site; everything else is a body local whose SSA register does
    /// not dominate the loop-exit block. Shared by every fold engine that
    /// emits the post-hoist (PerFieldPhi, version-DAG).
    fn collect_swan_song_locals(&mut self) {
        let fields = self.ctx.field_index_map.clone();
        let constants = self
            .ctx
            .constants
            .keys()
            .cloned()
            .collect::<std::collections::HashSet<_>>();
        let mut locals = std::collections::HashSet::new();
        for block in &self.fun.pending_post_hoist {
            collect_hoist_identifiers_expr_stmts(block, &fields, &constants, &mut locals);
        }
        self.fun.swan_song_locals = locals;
    }

    pub(crate) fn emit_version_dag_main(
        &mut self,
        out: &mut String,
        counter_idx: usize,
        total_idx: Option<usize>,
        total_const_name: Option<&str>,
        bound_literal: Option<i64>,
        body: &[Statement],
        write_set: &HashSet<String>,
        is_decreasing: bool,
        counter_var: Option<&str>,
        free_after: &[String],
        node_name: &str,
        watchdog: Option<&crate::ast::top::WatchdogSpec>,
    ) -> bool {
        use crate::analysis::node_decompose::{PredicateClass, Segment, split_into_segments};
        // 2026-08-23 (vd-phi repro fix): a body that ENDS THE PROGRAM mid-loop
        // (endprogram inside a guard) emits `ret` inside the present/latch
        // blocks — the header phis then cite predecessors whose terminators
        // are dead and the whole fold emits invalid IR. The general
        // PerFieldPhi path handles early termination proven-correctly, so
        // DECLINE the fold when any segment body terminates.
        let body_terminates = body.iter().any(|st| {
            matches!(st, Statement::EndProgram(_)) || {
                let mut found = false;
                if let Statement::Guarded(_, inner) = st {
                    found = inner.iter().any(|s2| {
                        matches!(s2, Statement::EndProgram(_))
                            || matches!(s2, Statement::Guarded(_, deeper)
                                if deeper.iter().any(|s3| matches!(s3, Statement::EndProgram(_))))
                    });
                }
                found
            }
        });
        if body_terminates {
            return false;
        }
        // 2026-09-07 (swan-song dominance fix): the exit block references the
        // post-hoist, whose let-locals must bind through ENTRY-block allocas
        // (entry dominates the guard-present block and the end block). Body
        // allocas defer to pending_struct_allocas and flush into the entry
        // block before the loop text — same shape as emit_countable_main's
        // loop_buf (the split happens inside, at the entry→header boundary).
        if !self.fun.pending_post_hoist.is_empty() {
            self.collect_swan_song_locals();
            self.fun.defer_struct_allocas = true;
        }
        let wrote = self.emit_version_dag_main_inner(
            out,
            counter_idx,
            total_idx,
            total_const_name,
            bound_literal,
            body,
            write_set,
            is_decreasing,
            counter_var,
            free_after,
            node_name,
            watchdog,
        );
        self.fun.defer_struct_allocas = false;
        wrote
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_version_dag_main_inner(
        &mut self,
        out: &mut String,
        counter_idx: usize,
        total_idx: Option<usize>,
        total_const_name: Option<&str>,
        bound_literal: Option<i64>,
        body: &[Statement],
        write_set: &HashSet<String>,
        is_decreasing: bool,
        counter_var: Option<&str>,
        free_after: &[String],
        node_name: &str,
        watchdog: Option<&crate::ast::top::WatchdogSpec>,
    ) -> bool {
        use crate::analysis::node_decompose::{PredicateClass, Segment, split_into_segments};
        let segments = split_into_segments(body);

        // Locate the single runtime guard and collect [pre] / [post] statements.
        let mut pre: Vec<Statement> = Vec::new();
        let mut post: Vec<Statement> = Vec::new();
        let mut runtime_guard: Option<(&Expr, &Vec<Statement>)> = None;
        let mut seen_guard = false;
        for seg in &segments {
            match seg {
                Segment::Compute(stmts) => {
                    if runtime_guard.is_none() {
                        pre.extend(stmts.clone());
                    } else {
                        post.extend(stmts.clone());
                    }
                }
                Segment::Guard {
                    condition,
                    body,
                    classification,
                    ..
                } => {
                    if seen_guard {
                        return false; // multiple guards — fall back to PerFieldPhi
                    }
                    seen_guard = true;
                    match classification {
                        PredicateClass::Runtime => {
                            runtime_guard = Some((condition, body));
                        }
                        // 2026-07-31: Static predicates are handled by inlining
                        // (always-true) or dropping (always-false). Both mean no
                        // runtime version split is needed — the guard body is
                        // either always executed or never, so we fold it into
                        // [pre]/[post] and let PerFieldPhi emit the single loop.
                        PredicateClass::AlwaysTrue | PredicateClass::AlwaysFalse => {
                            return false;
                        }
                    }
                }
            }
        }
        let Some((guard_cond, guard_body)) = runtime_guard else {
            return false; // no runtime guard — PerFieldPhi
        };

        // ── Emit @main with the guard-absent loop + guard-present block ──
        let c0 = self.fun.txn_counter;
        let vd_prefix = format!("vd{}", c0);
        self.fun.txn_counter += 1;
        let header_label = format!(".{}_header", vd_prefix);
        let absent_label = format!(".{}_absent", vd_prefix);
        let latch_label = format!(".{}_latch", vd_prefix);
        let present_label = format!(".{}_present", vd_prefix);
        // 2026-11-03: dedicated backedge trampolines. The bodies can emit inline
        // control flow (arena bump/grow, when/match, bounds guards), so their
        // final block is not necessarily `latch_label`/`present_label`. The
        // header phi's incoming block must be a block known ahead of time and
        // reached by exactly one `br` — this mirrors the established `.cdl_`
        // latch convention and the captured-final-block pattern
        // (`body_final`/`guard_pred` in emit_countable_main).
        let latch_end_label = format!(".{}_latch_end", vd_prefix);
        let present_end_label = format!(".{}_present_end", vd_prefix);
        let end_label = format!(".{}_end", vd_prefix);

        self.emit_main_header(out, "#0", true);
        self.emit_state_base(out);
        self.emit_inline_init_stores(out, "%state");
        // 2026-09-07 (init-block phi predecessor fix): a state field's `op
        // Init` may emit blocks (HashMap.init's match). The version-DAG
        // header's single predecessor is `entry`, so reset the stale block.
        self.fun.cur_block = None;
        let bound_reg = self.fun.next_reg_with_prefix("vdb");
        self.emit_countable_load_bound(
            out,
            &bound_reg,
            total_idx,
            total_const_name,
            bound_literal,
            c0,
        );
        let (init_name, _) = self.emit_state_load_i64_by_idx(out, "  ", counter_idx);

        let mut sorted_fields: Vec<&String> = write_set.iter().collect();
        sorted_fields.sort();
        let mut phi_field_init: HashMap<String, String> = HashMap::new();
        for fname in &sorted_fields {
            let idx = match self.ctx.field_index_map.get(fname.as_str()) {
                Some(&i) => i,
                None => continue,
            };
            let (init_f, _) = self.emit_state_load_i64_by_idx(out, "  ", idx);
            phi_field_init.insert((*fname).clone(), init_f);
        }
        // 2026-09-07 (init-block phi predecessor fix): cite the block the
        // init loads + `br` emit into (self.fun.cur_block, or "entry" when no
        // block-emitting init ran) as the header's init predecessor.
        let init_pred = self
            .fun
            .cur_block
            .clone()
            .unwrap_or_else(|| "entry".to_string());

        // Pre-generate backedge register names: one set for the latch, one for
        // the present block (both are header predecessors). The counter's
        // backedge registers live in these maps too (indexed by counter_var).
        let mut be_latch_regs: HashMap<String, String> = HashMap::new();
        let mut be_present_regs: HashMap<String, String> = HashMap::new();
        for fname in &sorted_fields {
            be_latch_regs.insert((*fname).clone(), self.fun.next_reg_with_prefix("bl"));
            be_present_regs.insert((*fname).clone(), self.fun.next_reg_with_prefix("bp"));
        }

        let counter_ty = self
            .ctx
            .field_types
            .get(counter_idx)
            .cloned()
            .unwrap_or_else(|| "i64".to_string());
        // 2026-09-07 (swan-song dominance fix): the loop text (header → ret)
        // buffers so the deferred swan-song-local allocas flush into the still
        // open ENTRY block before the loop text — identical to
        // emit_countable_main's loop_buf pattern.
        let mut vd_loop = String::new();
        let real_out = out;
        let out = &mut vd_loop;
        writeln!(out, "  br label %{}", header_label).ok();

        // ── Header: per-field phis ───────────────────────────────────
        // 2026-07-31: Minimal-state classification (Phase 7). Fields never
        // written in the loop are hoisted (no phi); fields written but never
        // read are dropped. Only loop-carried fields get phis. The body
        // includes the guard, so a field read only by the guard is carried.
        writeln!(out, "{}:", header_label).ok();
        self.fun.phi_field_regs.clear();
        self.fun.backedge_field_regs.clear();
        let counter_name = self.fun.next_reg_with_prefix("vdc");
        let counter_key = counter_var
            .map(|s| s.to_string())
            .unwrap_or_else(|| "count".to_string());
        let be_l_count = be_latch_regs
            .get(&counter_key)
            .cloned()
            .unwrap_or_else(|| self.fun.next_reg_with_prefix("bl"));
        let be_p_count = be_present_regs
            .get(&counter_key)
            .cloned()
            .unwrap_or_else(|| self.fun.next_reg_with_prefix("bp"));
        writeln!(
            out,
            "  {} = phi {} [ {}, %{} ], [ {}, %{} ], [ {}, %{} ]",
            counter_name,
            counter_ty,
            init_name,
            init_pred,
            be_l_count,
            latch_end_label,
            be_p_count,
            present_end_label
        )
        .ok();
        for fname in &sorted_fields {
            if let Some(cv) = counter_var {
                if fname.as_str() == cv {
                    self.fun
                        .phi_field_regs
                        .insert((*fname).clone(), counter_name.clone());
                    continue;
                }
            }
            let phi_f = self.fun.next_reg_with_prefix("vdf");
            let be_l = be_latch_regs
                .get(fname.as_str())
                .cloned()
                .unwrap_or_else(|| self.fun.next_reg_with_prefix("bl"));
            let be_p = be_present_regs
                .get(fname.as_str())
                .cloned()
                .unwrap_or_else(|| self.fun.next_reg_with_prefix("bp"));
            let init_f = phi_field_init
                .get(fname.as_str())
                .cloned()
                .unwrap_or_else(|| "0".to_string());
            let phi_ty = self
                .ctx
                .field_index_map
                .get(fname.as_str())
                .and_then(|idx| self.ctx.field_types.get(*idx))
                .cloned()
                .unwrap_or_else(|| "i64".to_string());
            // 2026-07-31: Minimal-state — loop-invariant fields are hoisted
            // (their entry load is the hoisted value, no phi); dead fields are
            // dropped; loop-carried fields get a phi.
            match self.current_loop_field(fname.as_str()) {
                Some(
                    crate::analysis::destination_model::LoopFieldRepresentation::LoopInvariant,
                ) => {
                    self.fun.phi_field_regs.insert((*fname).clone(), init_f);
                }
                Some(crate::analysis::destination_model::LoopFieldRepresentation::Dead) => {
                    // Skipped — no phi, no backedge, body writes dropped.
                }
                _ => {
                    writeln!(
                        out,
                        "  {} = phi {} [ {}, %{} ], [ {}, %{} ], [ {}, %{} ]",
                        phi_f,
                        phi_ty,
                        init_f,
                        init_pred,
                        be_l,
                        latch_end_label,
                        be_p,
                        present_end_label
                    )
                    .ok();
                    self.fun.phi_field_regs.insert((*fname).clone(), phi_f);
                }
            }
        }
        // 2026-07-31: Save the header phi registers — the present block must
        // read them (they dominate it), not the absent body's post-[pre] regs.
        let header_phi_regs: HashMap<String, String> = self.fun.phi_field_regs.clone();
        // 2026-07-31: Exit check AT THE HEADER — evaluated before the guard
        // predicate, so the present block never fires at count == bound.
        // count < bound → absent_body; count >= bound → end.
        let cmp_counter_h = if counter_ty != "i64" {
            let w = self.fun.next_reg_with_prefix("vdw");
            writeln!(out, "  {} = sext {} {} to i64", w, counter_ty, counter_name).ok();
            w
        } else {
            counter_name.clone()
        };
        let done_h = self.fun.next_reg_with_prefix("vdd");
        if is_decreasing {
            writeln!(
                out,
                "  {} = icmp sgt i64 {}, {}",
                done_h, cmp_counter_h, bound_reg
            )
            .ok();
        } else {
            writeln!(
                out,
                "  {} = icmp slt i64 {}, {}",
                done_h, cmp_counter_h, bound_reg
            )
            .ok();
        }
        // 2026-10-17 (readiness gate 1): the watchdog liveness gate — this
        // engine previously dropped the contract silently (BUGS.md). The
        // gate's hold label IS the absent (pre) block label (the helper emits
        // it; the no-watchdog branch emits it below). `within` bounds are
        // refused: they need a counter-fold dispatch's counter/clock.
        if let Some(wd) = watchdog {
            if wd.cycles_bound.is_some() || wd.deadline_ns.is_some() {
                eprintln!(
                    "error: node '{}' declares a watchdog with `within` bounds, but its dispatch is the version-DAG fold — bounds need a counter-fold dispatch (a bounded counter with increments). Give the node a bounded counter or drop the bounds.",
                    node_name
                );
                std::process::exit(1);
            }
            let hold_absent = absent_label.clone();
            let g = crate::backend::llvm::WatchdogGateLabels {
                counter_reg: None,
                start_reg: None,
                hold_label: &hold_absent,
                exit_label: &end_label,
            };
            self.emit_watchdog_gate(out, "  ", wd, &g);
        } else {
            writeln!(
                out,
                "  br i1 {}, label %{}, label %{}",
                done_h, absent_label, end_label
            )
            .ok();
            // ── Guard-absent body: [pre], predicate check ───────────────
            writeln!(out, "{}:", absent_label).ok();
        }
        self.fun.pending_phi_backedge.clear();
        for fname in &sorted_fields {
            let init_val = self
                .fun
                .phi_field_regs
                .get(fname.as_str())
                .cloned()
                .unwrap_or_else(|| "0".to_string());
            self.fun
                .pending_phi_backedge
                .insert((*fname).clone(), init_val);
        }
        self.emit_countable_body(out, &pre, write_set, &mut vec![]);
        // Update phi_field_regs to post-[pre] values so the predicate reads them.
        for fname in &sorted_fields {
            if let Some(v) = self.fun.pending_phi_backedge.get(fname.as_str()) {
                self.fun.phi_field_regs.insert((*fname).clone(), v.clone());
            }
        }
        // Evaluate the guard predicate at the split point.
        let pred_reg = self.emit_expr(out, guard_cond, "  ");
        let pred_bool = self.fun.next_reg_with_prefix("vdb");
        writeln!(out, "  {} = trunc i8 {} to i1", pred_bool, pred_reg.name).ok();
        writeln!(
            out,
            "  br i1 {}, label %{}, label %{}",
            pred_bool, present_label, latch_label
        )
        .ok();

        // ── Latch: [post] + backedge to header ──────────────────────
        writeln!(out, "{}:", latch_label).ok();
        self.emit_countable_body(out, &post, write_set, &mut vec![]);
        // 2026-07-31: The counter increment lives in [pre] or [post] (the
        // source's `count = count + 1` statement). After [post],
        // pending_phi_backedge[count] holds the incremented value. The loop
        // below emits an identity copy to be_latch_regs[count] — the register
        // the header's counter phi references from the latch predecessor.
        // Emit latch backedges for fields (including the counter).
        for fname in &sorted_fields {
            if let Some(be_f) = be_latch_regs.get(fname.as_str()) {
                let val = self
                    .fun
                    .pending_phi_backedge
                    .get(fname.as_str())
                    .cloned()
                    .unwrap_or_else(|| {
                        self.fun
                            .phi_field_regs
                            .get(fname.as_str())
                            .cloned()
                            .unwrap_or_else(|| "0".to_string())
                    });
                let field_ty = self
                    .ctx
                    .field_index_map
                    .get(fname.as_str())
                    .and_then(|idx| self.ctx.field_types.get(*idx))
                    .cloned()
                    .unwrap_or_else(|| "i64".to_string());
                emit_carry_copy(out, &be_f, &field_ty, &val);
            }
        }
        // 2026-07-31: Exit check is at the header; the latch just backs to it.
        writeln!(out, "  br label %{}", latch_end_label).ok();
        writeln!(out, "{}:", latch_end_label).ok();
        writeln!(out, "  br label %{}", header_label).ok();

        // ── Guard-present block: [pre] [guard] [post] ───────────────
        writeln!(out, "{}:", present_label).ok();
        // 2026-07-31: Restore phi_field_regs to the header phis so the
        // present block's [pre] reads the loop-carried values (which dominate
        // it), not the absent body's post-[pre] registers (sibling block).
        self.fun.phi_field_regs = header_phi_regs.clone();
        self.fun.last_val_temps.clear();
        self.fun.last_val_types.clear();
        self.fun.pending_phi_backedge.clear();
        for fname in &sorted_fields {
            let init_val = self
                .fun
                .phi_field_regs
                .get(fname.as_str())
                .cloned()
                .unwrap_or_else(|| "0".to_string());
            self.fun
                .pending_phi_backedge
                .insert((*fname).clone(), init_val);
        }
        self.emit_countable_body(out, &pre, write_set, &mut vec![]);
        self.emit_countable_body(out, guard_body, write_set, &mut vec![]);
        self.emit_countable_body(out, &post, write_set, &mut vec![]);
        // Present-backedges to the header. The counter increment is in
        // [pre]/[post]; the loop below emits be_present_regs[count] from
        // pending_phi_backedge — the register the header phi references
        // from the present predecessor.
        for fname in &sorted_fields {
            if let Some(be_f) = be_present_regs.get(fname.as_str()) {
                let val = self
                    .fun
                    .pending_phi_backedge
                    .get(fname.as_str())
                    .cloned()
                    .unwrap_or_else(|| {
                        self.fun
                            .phi_field_regs
                            .get(fname.as_str())
                            .cloned()
                            .unwrap_or_else(|| "0".to_string())
                    });
                let field_ty = self
                    .ctx
                    .field_index_map
                    .get(fname.as_str())
                    .and_then(|idx| self.ctx.field_types.get(*idx))
                    .cloned()
                    .unwrap_or_else(|| "i64".to_string());
                emit_carry_copy(out, &be_f, &field_ty, &val);
            }
        }
        writeln!(out, "  br label %{}", present_end_label).ok();
        writeln!(out, "{}:", present_end_label).ok();
        writeln!(out, "  br label %{}", header_label).ok();

        // ── End: post-loop prints ───────────────────────────────────
        writeln!(out, "{}:", end_label).ok();
        // 2026-07-31: Materialize ALL written fields' final values to %State.
        // The end block is a successor of the header, so it references the
        // header phi registers (which dominate it), NOT the absent body's
        // post-[pre] registers (sibling block). The post-loop swan song reads
        // these from %State — boundary-only fields (e.g. `escapes`) must be
        // stored here or the print reads the initial value.
        self.fun.phi_field_regs = header_phi_regs;
        for fname in &sorted_fields {
            if let Some(&idx) = self.ctx.field_index_map.get(fname.as_str()) {
                let phi = self
                    .fun
                    .phi_field_regs
                    .get(fname.as_str())
                    .cloned()
                    .unwrap_or_else(|| "0".to_string());
                self.emit_state_store_i64_by_idx(out, "  ", idx, &phi);
            }
        }
        let hoist = self.fun.pending_post_hoist.clone();
        if !hoist.is_empty() {
            // 2026-09-07 (swan-song dominance fix): clear pending_phi_backedge
            // with the other loop SSA maps — it carries guard-present/absent
            // body registers (e.g. mandelbrot's %t207 from .vd3_present) that
            // do NOT dominate this end block (a sibling of the header). The
            // final values were just stored to %State above; hoisted reads
            // resolve via %State loads or the entry-block swan-song slots.
            self.fun.pending_phi_backedge.clear();
            self.fun.phi_field_regs.clear();
            self.fun.last_val_temps.clear();
            for group in &hoist {
                self.emit_countable_body(out, group, &HashSet::new(), &mut vec![]);
            }
        }
        // 2026-08-06 (Phase 9): garbage scheduling for the version-DAG fold
        // path — free after the loop closes, like the other fold emitters.
        self.emit_scheduled_frees(out, free_after);
        // 2026-09-11 (buffered stdout): flush the stdlib buffer before main
        // returns — the tail bytes reach the fd. Gated: bare/no-stdlib
        // programs have no stdout_flush and get neither call nor declare.
        self.emit_stdout_flush_tail(out);
        writeln!(out, "  ret i32 0").ok();
        writeln!(out, "}}").ok();
        writeln!(out).ok();
        // 2026-09-07: splice — deferred swan-song-local allocas land in the
        // still-open entry block, then the buffered loop text follows.
        self.flush_pending_struct_allocas(real_out);
        real_out.push_str(&vd_loop);
        true
    }

    // ═══════════════════════════════════════════════════════════════
    // Countable Loop Helpers
    // ═══════════════════════════════════════════════════════════════

    /// Load the loop bound into a register: from a state field, a const
    /// name, or 0.
    /// 2026-11-03 (arena scope reset): is it sound to reset the arena at the
    /// start of each iteration of this bounded body? True iff every Alloc#
    /// result is bound to a body-local `let` and used ONLY as an argument to a
    /// known non-retaining intrinsic (so no pointer can survive the iteration
    /// via a state field, collection, return, or outer variable), and the
    /// guard body adds no arena allocation that violates the same rule.
    fn arena_scope_reset_safe(
        &self,
        inner: &[crate::ast::Statement],
        guard: &[crate::ast::Statement],
    ) -> bool {
        let mut inner_vars = Vec::new();
        Self::collect_alloc_vars(inner, &mut inner_vars);
        if inner_vars.is_empty() {
            return false;
        }
        // Every Alloc# must be a collected body-local let — otherwise an
        // unbound allocation would be reset without its uses being checked.
        let inner_allocs: usize = inner.iter().map(Self::count_allocs_stmt).sum();
        if inner_allocs != inner_vars.len() {
            return false;
        }
        if !inner_vars
            .iter()
            .all(|v| Self::stmts_use_var_safely(inner, v))
        {
            return false;
        }
        // Guard allocations must obey the same rule (or be absent).
        let mut guard_vars = Vec::new();
        Self::collect_alloc_vars(guard, &mut guard_vars);
        guard_vars
            .iter()
            .all(|v| Self::stmts_use_var_safely(guard, v))
    }

    fn expr_has_alloc(e: &crate::ast::Expr) -> bool {
        use crate::ast::Expr;
        match e {
            Expr::Call(n, _, _) if n == "Alloc#" => true,
            Expr::Call(_, args, _) => args.iter().any(Self::expr_has_alloc),
            Expr::BinaryOp(_, l, r) => Self::expr_has_alloc(l) || Self::expr_has_alloc(r),
            Expr::UnaryOp(_, x)
            | Expr::Cast(x, _)
            | Expr::IsType(x, _)
            | Expr::Deref(x)
            | Expr::AddrOf(x)
            | Expr::Consume(x)
            | Expr::Await(x)
            | Expr::Field(x, _) => Self::expr_has_alloc(x),
            Expr::Index(x, i) => Self::expr_has_alloc(x) || Self::expr_has_alloc(i),
            Expr::Tuple(xs) | Expr::List(xs) => xs.iter().any(Self::expr_has_alloc),
            Expr::If(c, t, el) => {
                Self::expr_has_alloc(c)
                    || Self::expr_has_alloc(t)
                    || el
                        .as_ref()
                        .map(|x| Self::expr_has_alloc(x))
                        .unwrap_or(false)
            }
            Expr::Block(stmts) => stmts.iter().any(Self::stmt_has_alloc),
            Expr::Match(x, arms) => {
                Self::expr_has_alloc(x) || arms.iter().any(|a| Self::expr_has_alloc(&a.body))
            }
            _ => false,
        }
    }

    fn stmt_has_alloc(st: &crate::ast::Statement) -> bool {
        use crate::ast::Statement;
        match st {
            Statement::Let { expr: Some(e), .. } => Self::expr_has_alloc(e),
            Statement::Assign(_, e) => Self::expr_has_alloc(e),
            Statement::ArrowAssign { value, .. } => Self::expr_has_alloc(value),
            Statement::Expression(e)
            | Statement::Term(Some(e))
            | Statement::EndProgram(Some(e))
            | Statement::Tail(e)
            | Statement::Check(e) => Self::expr_has_alloc(e),
            Statement::Guarded(c, b) => {
                Self::expr_has_alloc(c) || b.iter().any(Self::stmt_has_alloc)
            }
            Statement::Block(b)
            | Statement::Defer(b)
            | Statement::Mutex(b)
            | Statement::SyncBlock(b) => b.iter().any(Self::stmt_has_alloc),
            Statement::Foreach { list, body, .. } => {
                Self::expr_has_alloc(list) || body.iter().any(Self::stmt_has_alloc)
            }
            Statement::Match { expr, arms } => {
                Self::expr_has_alloc(expr)
                    || arms.iter().any(|a| a.body.iter().any(Self::stmt_has_alloc))
            }
            _ => false,
        }
    }

    fn collect_alloc_vars(stmts: &[crate::ast::Statement], out: &mut Vec<String>) {
        for st in stmts {
            Self::collect_alloc_vars_stmt(st, out);
        }
    }

    fn collect_alloc_vars_stmt(st: &crate::ast::Statement, out: &mut Vec<String>) {
        use crate::ast::Statement;
        match st {
            Statement::Let {
                name,
                expr: Some(e),
                ..
            } if Self::expr_has_alloc(e) => out.push(name.clone()),
            Statement::Guarded(_, b)
            | Statement::Block(b)
            | Statement::Defer(b)
            | Statement::Mutex(b)
            | Statement::SyncBlock(b) => Self::collect_alloc_vars(b, out),
            Statement::Foreach { body, .. } => Self::collect_alloc_vars(body, out),
            Statement::Match { arms, .. } => {
                for a in arms {
                    Self::collect_alloc_vars(&a.body, out);
                }
            }
            _ => {}
        }
    }

    fn count_allocs_expr(e: &crate::ast::Expr) -> usize {
        use crate::ast::Expr;
        match e {
            Expr::Call(n, args, _) => {
                (if n == "Alloc#" { 1 } else { 0 })
                    + args.iter().map(Self::count_allocs_expr).sum::<usize>()
            }
            Expr::BinaryOp(_, l, r) => Self::count_allocs_expr(l) + Self::count_allocs_expr(r),
            Expr::UnaryOp(_, x)
            | Expr::Cast(x, _)
            | Expr::IsType(x, _)
            | Expr::Deref(x)
            | Expr::AddrOf(x)
            | Expr::Consume(x)
            | Expr::Await(x)
            | Expr::Field(x, _) => Self::count_allocs_expr(x),
            Expr::Index(x, i) => Self::count_allocs_expr(x) + Self::count_allocs_expr(i),
            Expr::Tuple(xs) | Expr::List(xs) => xs.iter().map(Self::count_allocs_expr).sum(),
            Expr::If(c, t, el) => {
                Self::count_allocs_expr(c)
                    + Self::count_allocs_expr(t)
                    + el.as_ref().map(|x| Self::count_allocs_expr(x)).unwrap_or(0)
            }
            Expr::Block(stmts) => stmts.iter().map(Self::count_allocs_stmt).sum(),
            Expr::Match(x, arms) => {
                Self::count_allocs_expr(x)
                    + arms
                        .iter()
                        .map(|a| Self::count_allocs_expr(&a.body))
                        .sum::<usize>()
            }
            _ => 0,
        }
    }

    fn count_allocs_stmt(st: &crate::ast::Statement) -> usize {
        use crate::ast::Statement;
        match st {
            Statement::Let { expr: Some(e), .. } => Self::count_allocs_expr(e),
            Statement::Assign(_, e) => Self::count_allocs_expr(e),
            Statement::ArrowAssign { value, .. } => Self::count_allocs_expr(value),
            Statement::Expression(e)
            | Statement::Term(Some(e))
            | Statement::EndProgram(Some(e))
            | Statement::Tail(e)
            | Statement::Check(e) => Self::count_allocs_expr(e),
            Statement::Guarded(c, b) => {
                Self::count_allocs_expr(c) + b.iter().map(Self::count_allocs_stmt).sum::<usize>()
            }
            Statement::Block(b)
            | Statement::Defer(b)
            | Statement::Mutex(b)
            | Statement::SyncBlock(b) => b.iter().map(Self::count_allocs_stmt).sum(),
            Statement::Foreach { list, body, .. } => {
                Self::count_allocs_expr(list)
                    + body.iter().map(Self::count_allocs_stmt).sum::<usize>()
            }
            Statement::Match { expr, arms } => {
                Self::count_allocs_expr(expr)
                    + arms
                        .iter()
                        .map(|a| a.body.iter().map(Self::count_allocs_stmt).sum::<usize>())
                        .sum::<usize>()
            }
            _ => 0,
        }
    }

    /// Every occurrence of `v` must be (transitively) inside a whitelisted
    /// call's argument list.
    fn expr_uses_var_safely(e: &crate::ast::Expr, v: &str, allowed: bool) -> bool {
        use crate::ast::Expr;
        const NON_RETAINING: &[&str] = &[
            "Store#",
            "VolatileStore#",
            "Load#",
            "VolatileLoad#",
            "Copy#",
            "Fill#",
            "Memset#",
        ];
        match e {
            Expr::Identifier(n) => n != v || allowed,
            Expr::Call(name, args, _) => {
                let a = NON_RETAINING.contains(&name.as_str());
                args.iter().all(|x| Self::expr_uses_var_safely(x, v, a))
            }
            Expr::BinaryOp(_, l, r) => {
                Self::expr_uses_var_safely(l, v, allowed)
                    && Self::expr_uses_var_safely(r, v, allowed)
            }
            Expr::UnaryOp(_, x)
            | Expr::Cast(x, _)
            | Expr::IsType(x, _)
            | Expr::Deref(x)
            | Expr::AddrOf(x)
            | Expr::Consume(x)
            | Expr::Await(x)
            | Expr::Field(x, _) => Self::expr_uses_var_safely(x, v, allowed),
            Expr::Index(x, i) => {
                Self::expr_uses_var_safely(x, v, allowed)
                    && Self::expr_uses_var_safely(i, v, allowed)
            }
            Expr::Tuple(xs) | Expr::List(xs) => {
                xs.iter().all(|x| Self::expr_uses_var_safely(x, v, allowed))
            }
            Expr::If(c, t, el) => {
                Self::expr_uses_var_safely(c, v, allowed)
                    && Self::expr_uses_var_safely(t, v, allowed)
                    && el
                        .as_ref()
                        .map(|x| Self::expr_uses_var_safely(x, v, allowed))
                        .unwrap_or(true)
            }
            Expr::Block(stmts) => Self::stmts_use_var_safely(stmts, v),
            _ => true,
        }
    }

    fn stmts_use_var_safely(stmts: &[crate::ast::Statement], v: &str) -> bool {
        use crate::ast::Statement;
        for st in stmts {
            let ok = match st {
                Statement::Let { expr: Some(e), .. } => Self::expr_uses_var_safely(e, v, false),
                Statement::Assign(_, e) => Self::expr_uses_var_safely(e, v, false),
                Statement::ArrowAssign { value, .. } => Self::expr_uses_var_safely(value, v, false),
                Statement::Expression(e)
                | Statement::Term(Some(e))
                | Statement::EndProgram(Some(e))
                | Statement::Tail(e)
                | Statement::Check(e) => Self::expr_uses_var_safely(e, v, false),
                Statement::Guarded(c, b) => {
                    Self::expr_uses_var_safely(c, v, false) && Self::stmts_use_var_safely(b, v)
                }
                Statement::Block(b)
                | Statement::Defer(b)
                | Statement::Mutex(b)
                | Statement::SyncBlock(b) => Self::stmts_use_var_safely(b, v),
                Statement::Foreach { list, body, .. } => {
                    Self::expr_uses_var_safely(list, v, false)
                        && Self::stmts_use_var_safely(body, v)
                }
                Statement::Match { expr, arms } => {
                    Self::expr_uses_var_safely(expr, v, false)
                        && arms.iter().all(|a| Self::stmts_use_var_safely(&a.body, v))
                }
                _ => true,
            };
            if !ok {
                return false;
            }
        }
        true
    }

    fn emit_countable_load_bound(
        &mut self,
        out: &mut String,
        bound_reg: &str,
        total_idx: Option<usize>,
        total_const_name: Option<&str>,
        bound_literal: Option<i64>,
        _c0: usize,
    ) {
        // 2026-07-20: Pre-allocated bound_reg — use hand-rolled GEP+load
        // because the centralized helper creates its own register name.
        if let Some(lit) = bound_literal {
            // 2026-08-08 (countdown-loop bound fix): a `[ticks < N]` countdown
            // with a compile-time LITERAL N emitted the loop bound as
            // `add i64 0, 1` (the final else fallback), so the loop ran once
            // regardless of N — every literal-bound countdown (spawn pools
            // sized by the analysis included) silently under-ran. Emit the
            // literal directly.
            writeln!(out, "  {} = add i64 0, {}", bound_reg, lit).ok();
        } else if let Some(ti) = total_idx {
            let gep = self.fun.next_reg_with_prefix("clb");
            writeln!(
                out,
                "  {} = getelementptr inbounds %State, ptr %state, i32 0, i32 {}",
                gep, ti
            )
            .ok();
            writeln!(out, "  {} = load i64, ptr {}, align 8", bound_reg, gep).ok();
        } else if let Some(tcn) = total_const_name {
            // 2026-07-17: Resolve bound from compile-time constant value first.
            if let Some((_, Expr::Decimal(val))) = self.ctx.constants.get(tcn) {
                writeln!(out, "  {} = add i64 0, {}", bound_reg, val).ok();
            } else if let Some(&idx) = self.ctx.field_index_map.get(tcn) {
                let gep = self.fun.next_reg_with_prefix("clb");
                writeln!(
                    out,
                    "  {} = getelementptr inbounds %State, ptr %state, i32 0, i32 {}",
                    gep, idx
                )
                .ok();
                writeln!(out, "  {} = load i64, ptr {}, align 8", bound_reg, gep).ok();
            } else if self.ctx.inits.contains_key(tcn) {
                // 2026-08-09 (init kind, Phase 3): the bound is a runtime-seeded
                // invariant — load its seeded global. Provably invariant, so the
                // fold is sound; no Unknown `add i64 0, 1` fallback.
                writeln!(out, "  {} = load i64, ptr @{}, align 8", bound_reg, tcn).ok();
            } else {
                writeln!(out, "  {} = add i64 0, 1", bound_reg).ok();
            }
        } else {
            writeln!(out, "  {} = add i64 0, 1", bound_reg).ok();
        }
    }

    /// Emit the body of a countable loop. Converts each Statement to the
    /// appropriate SSA load + op + store sequence.
    /// 2026-07-29: SLP gating removed — proven counterproductive. LLVM's SLP
    /// vectorizer has its own cost model. See docs/plans/2026-07-29-full-recovery-plan.md §7.
    fn emit_countable_body(
        &mut self,
        out: &mut String,
        body: &[Statement],
        write_set: &HashSet<String>,
        hoisted: &mut Vec<Vec<Statement>>,
    ) {
        let mut i = 0;
        while i < body.len() {
            let stmt = &body[i];
            match stmt {
                // 2026-11-10 (SPEC §8.11): tests never reach the loop engine.
                Statement::Expect(_) => {
                    i += 1;
                    continue;
                }
                Statement::Let {
                    name,
                    expr: Some(e),
                    ty,
                    ..
                } => {
                    let reg = self.emit_expr(out, e, "  ");
                    // 2026-10-08 (stabilise-for-use T1, Phase 5c): a `dyn <Trait>`
                    // let inside a countable loop body coerces its concrete RHS
                    // into the fat pointer (the loop engine has its own Let path
                    // — emit_statement's dyn arm is bypassed), and records the
                    // concrete type for the member-call dispatch.
                    let reg = match ty {
                        Some(crate::ast::Type::Dyn(inner)) => {
                            // 2026-10-09 (dyn identity-in-value): if the RHS is
                            // ALREADY a `dyn` of the same trait (a flowed value —
                            // e.g. the return of a `defn`), pass it through
                            // unchanged (the tag is already in the value's tag
                            // slot). Re-wrapping would double-box the fat pointer.
                            let already_dyn = matches!(&reg.ty, crate::ast::Type::Dyn(rhs)
                                if matches!((inner.as_ref(), rhs.as_ref()),
                                    (crate::ast::Type::Custom(a), crate::ast::Type::Custom(b)) if a == b));
                            if already_dyn {
                                reg
                            } else {
                                let concrete = match &reg.ty {
                                    crate::ast::Type::Custom(n)
                                    | crate::ast::Type::Applied(n, _) => n.clone(),
                                    other => panic!(
                                        "dyn coercion (loop body): RHS type {:?} is not a concrete struct/obj or an already-dyn value of the same trait",
                                        other
                                    ),
                                };
                                let trait_name = match inner.as_ref() {
                                    crate::ast::Type::Custom(n) => n.clone(),
                                    other => panic!(
                                        "dyn <...>: inner trait type {:?} is not a named trait",
                                        other
                                    ),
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
                                self.coerce_to_dyn(
                                    out,
                                    "  ",
                                    &reg.name,
                                    &trait_name,
                                    &concrete,
                                    tag,
                                    "  ",
                                )
                            }
                        }
                        _ => reg,
                    };
                    // 2026-09-07 (swan-song dominance fix): a let-local read by
                    // the pending post-hoist binds through a preheader-flushed
                    // alloca (pending_struct_allocas) instead of its body SSA
                    // register — the exit-block hoisted print loads the slot,
                    // which dominates the exit and holds the last-iteration
                    // value. Body-defined registers referenced from the exit
                    // block are a dominance violation (async-ready-gate:
                    // `produced` from briev_await). This arm mirrors the
                    // emit_stmt.rs Let hook — the countable body has its own
                    // statement walk and never routes through emit_statement.
                    let is_struct_ty = match &reg.ty {
                        crate::ast::Type::Custom(n) | crate::ast::Type::Applied(n, _) => {
                            self.ctx.struct_types.contains_key(n)
                        }
                        _ => false,
                    };
                    let reg = if self.fun.swan_song_locals.contains(name)
                        && !self.fun.let_binding_allocas.contains(&reg.name)
                        && !is_struct_ty
                        && !self.is_coll_type(&reg.ty)
                    {
                        let slot_ty = self.llvm_type(&reg.ty);
                        let slot = self.fun.next_reg_with_prefix("sslv");
                        self.fun
                            .pending_struct_allocas
                            .push(format!("  {} = alloca {}, align 8", slot, slot_ty));
                        let store_val = self.ensure_typed_value(
                            out,
                            "  ",
                            &slot_ty,
                            &reg.name,
                            Some(reg.ty.clone()),
                            None,
                        );
                        writeln!(out, "  store {} {}, ptr {}", slot_ty, store_val, slot).ok();
                        self.fun.let_binding_allocas.insert(slot.clone());
                        crate::backend::llvm::TypedRegister {
                            name: slot,
                            ty: reg.ty.clone(),
                        }
                    } else {
                        reg
                    };
                    self.fun
                        .last_val_temps
                        .insert(name.clone(), reg.name.clone());
                    self.fun.last_val_types.insert(name.clone(), reg.ty.clone());
                    // 2026-08-26 (async Phase C): track defn-spawn / handle-
                    // move bindings so a later `free` cancels through the
                    // scheduler (the standard emitter's FreeHint arm reads
                    // this set). Mirrors emit_stmt's Let hook.
                    match e {
                        crate::ast::Expr::Spawn { type_name, .. }
                            if self.ctx.defn_params.contains_key(type_name.as_str()) =>
                        {
                            self.fun.task_handle_names.insert(name.clone());
                        }
                        crate::ast::Expr::Identifier(src)
                            if self.fun.task_handle_names.contains(src) =>
                        {
                            self.fun.task_handle_names.insert(name.clone());
                        }
                        _ => {}
                    }
                    // 2026-08-07 (instance pools): a spawned handle local
                    // (`let h: Counter = spawn ...`) must bind through
                    // let_bindings/let_binding_types too — the member-call /
                    // field resolution (instance_prefix_for) reads those, not
                    // last_val_temps. Without them h.inc() fell back to the
                    // boxed self (inttoptr the row) and dereferenced address 1.
                    self.fun.let_bindings.insert(name.clone(), reg.name.clone());
                    // 2026-08-26 (async Phase D): a declared Event<T> pin wins
                    // over the column-read register type. A port projection
                    // (`let wire: Event<P> = bus.evt`) loads an i64 wire id
                    // whose column row types as Int; without the pin the
                    // spawn-site wrapper re-wraps the arg into a PRIVATE slot
                    // and payload projections deref address 0.
                    //
                    // 2026-11-18 (D1, BUGS.md loop-carried Float): the Event pin
                    // was the local form of a general rule — THE DECLARED TYPE
                    // WINS — and applying it only there left every other declared
                    // local typed from its INITIALISER. `let acc_: Float = 0;`
                    // registered Int, so `emit_foreach_statement` gave the carrier
                    // an i64 slot: the accumulator was round-tripped through an
                    // integer each iteration (sitofp → fadd → fptosi, losing its
                    // fraction) and the loop backedge read an i64 into `fadd
                    // float`. The value is coerced with `coerce_register_value` —
                    // the helper whose doc comment cites this exact case
                    // (int-literal-float-init) and which the ordinary `let` path
                    // already uses, so handle-like declared types pass through
                    // unchanged.
                    if let Statement::Let { ty: Some(dt), .. } = stmt {
                        let coerced = self.coerce_register_value(out, "  ", &reg, dt);
                        self.fun
                            .let_bindings
                            .insert(name.clone(), coerced.name.clone());
                        self.fun.let_binding_types.insert(name.clone(), dt.clone());
                        self.fun.let_original_types.insert(name.clone(), dt.clone());
                    } else {
                        self.fun
                            .let_binding_types
                            .insert(name.clone(), reg.ty.clone());
                        self.fun
                            .let_original_types
                            .insert(name.clone(), reg.ty.clone());
                    }
                }
                Statement::Assign(lhs, expr) => {
                    let lhs_name = Self::assign_target_name(lhs);
                    let val = self.emit_expr(out, expr, "  ");
                    // 2026-08-01 (A9b): `<-` op dispatch — when the LHS is a
                    // collection with an InsertAt op binding (`queue <- count`),
                    // emit the self-bound member call (push) instead of a scalar
                    // field backedge. The collection field is aggregate (excluded
                    // from the phis); its data write is memory-resident in %State.
                    let insert_strat = self.find_insert_strategy(lhs).cloned();
                    if let Some(op_def) = &insert_strat {
                        if super::emit_stmt::emit_strategy_member_call(
                            self,
                            out,
                            "  ",
                            lhs,
                            op_def,
                            Some(&val.name),
                            Some(&val.ty),
                        )
                        .is_none()
                        {
                            super::emit_stmt::emit_strategy_fn_call(
                                self,
                                out,
                                "  ",
                                lhs,
                                op_def,
                                Some(&val.name),
                                Some(&val.ty),
                            );
                        }
                        i += 1;
                        continue;
                    }
                    if let Some(ref n) = lhs_name {
                        if write_set.contains(n) {
                            // 2026-07-29: Vector phi routing — if field belongs to
                            // a vector group, record_field_update instead of scalar backedge.
                            // Clone lookup data to avoid borrow conflicts with &mut self.fun.
                            let is_vector_grouped = self.fun.field_to_phi.contains_key(n.as_str());
                            let (groups_clone, lane_map_clone) = if is_vector_grouped {
                                (
                                    Some(self.fun.active_vector_groups.clone()),
                                    Some(self.fun.field_to_lane.clone()),
                                )
                            } else {
                                (None, None)
                            };
                            if let (Some(ref g), Some(ref l)) = (groups_clone, lane_map_clone) {
                                crate::backend::llvm::vector_phi::record_field_update(
                                    &mut self.fun,
                                    n,
                                    &val.name,
                                    g,
                                    l,
                                );
                            } else {
                                // 2026-07-21: Float fields use native type in backend —
                                // skip adapt_to_i64 and store the float value directly.
                                let field_ty = self
                                    .ctx
                                    .field_index_map
                                    .get(n)
                                    .and_then(|idx| self.ctx.field_types.get(*idx))
                                    .cloned()
                                    .unwrap_or_else(|| "i64".to_string());
                                if field_ty == "float" || field_ty == "double" {
                                    self.fun
                                        .pending_phi_backedge
                                        .insert(n.clone(), val.name.clone());
                                } else if field_ty == "i64" {
                                    // 2026-08-10: Bool/String/Data/Ptr slots are
                                    // i64 — box the value (adapt_to_i64 widens
                                    // i32→i64, ptrtoints, etc.) so the backedge
                                    // phi (typed field_ty=i64) matches.
                                    let boxed = self.adapt_to_i64(out, "  ", &val);
                                    self.fun.pending_phi_backedge.insert(n.clone(), boxed);
                                } else {
                                    // 2026-08-10: flexible Int/UInt slots are
                                    // i{int_bits} (i32 wasm32) — the body value
                                    // is already that width (binop_int_type),
                                    // so the backedge phi gets it directly.
                                    // adapt_to_i64 here would emit
                                    // `sext i32 <i32 val> to i64`, mismatching
                                    // the `phi i32` backedge.
                                    self.fun
                                        .pending_phi_backedge
                                        .insert(n.clone(), val.name.clone());
                                }
                            }
                        }
                        // 2026-07-17: When post-loop hoisted prints need final values,
                        // emit state stores for ALL fields, not just phi-tracked ones.
                        // Without this, fields outside the capped write_set (max 6)
                        // silently lose their values between iterations — the body
                        // computes the new value, but it's never stored back to %State.
                        if self.fun.needs_state_stores_in_body {
                            if let Some(&idx) = self.ctx.field_index_map.get(n) {
                                // 2026-07-20: Intentionally hand-rolled — needs adapt_to_i64
                                // fallback when val_ty != field_ty (float→i64 store).
                                // 2026-07-19: Store with native type for %State struct
                                // compatibility. Phi backedge uses i64, but the state
                                // store matches the field's LLVM type (float/double).
                                let field_ty = &self.ctx.field_types[idx];
                                let val_ty = self.llvm_type(&val.ty);
                                let gep = self.fun.next_reg_with_prefix("cms");
                                writeln!(out, "  {} = getelementptr inbounds %State, ptr %state, i32 0, i32 {}",
                                    gep, idx).ok();
                                if val_ty == *field_ty {
                                    writeln!(
                                        out,
                                        "  store {} {}, ptr {}, align 8",
                                        field_ty, val.name, gep
                                    )
                                    .ok();
                                } else {
                                    let boxed = self.adapt_to_i64(out, "  ", &val);
                                    writeln!(out, "  store i64 {}, ptr {}, align 8", boxed, gep)
                                        .ok();
                                }
                            }
                        }
                        self.fun.last_val_temps.insert(n.clone(), val.name.clone());
                        self.fun.last_val_types.insert(n.clone(), val.ty.clone());
                    }
                    // 2026-07-21: Handle pointer-indexed stores (data[idx] = val)
                    // and deref stores (*ptr = val) inside convergence loops.
                    // Without this, emit_countable_body silently drops these
                    // assignments (assign_target_name returns None for non-Ident).
                    match lhs {
                        Expr::Index(obj, idx) => {
                            // 2026-08-01 (B): array-state field store
                            // (`f[i] = v` for Float[16]) — route through
                            // emit_array_state_store like the normal path. The
                            // countdown previously only handled Ptr-indexed
                            // stores, silently DROPPING array-state writes
                            // (the seed + the loop's f[j]=n[j] both vanished).
                            if super::emit_stmt::emit_array_state_store(
                                self, out, "  ", obj, idx, &val,
                            ) {
                                i += 1;
                                continue;
                            }
                            let obj_reg = self.emit_expr(out, obj, "  ");
                            if matches!(obj_reg.ty, Type::Ptr(_)) {
                                let idx_reg = self.emit_expr(out, idx, "  ");
                                let ptr = self.fun.gen_reg();
                                writeln!(out, "  {} = inttoptr i64 {} to ptr", ptr, obj_reg.name)
                                    .ok();
                                let gep = self.fun.gen_reg();
                                let offset = self.fun.gen_reg();
                                // Only List/tuple literals have a length header at slot 0.
                                if matches!(obj.as_ref(), Expr::List(_) | Expr::Tuple(_)) {
                                    writeln!(out, "  {} = add i64 {}, 1", offset, idx_reg.name)
                                        .ok();
                                } else {
                                    writeln!(out, "  {} = add i64 {}, 0", offset, idx_reg.name)
                                        .ok();
                                }
                                writeln!(
                                    out,
                                    "  {} = getelementptr i64, ptr {}, i64 {}",
                                    gep, ptr, offset
                                )
                                .ok();
                                writeln!(out, "  store i64 {}, ptr {}", val.name, gep).ok();
                            }
                        }
                        Expr::Deref(inner) => {
                            let ptr_reg = self.emit_expr(out, inner, "  ");
                            // 2026-07-30: Ptr values are stored as i64 internally;
                            // convert back to LLVM ptr before storing through.
                            let store_ptr = if matches!(ptr_reg.ty, Type::Ptr(_)) {
                                let p = self.fun.gen_reg();
                                writeln!(out, "  {} = inttoptr i64 {} to ptr", p, ptr_reg.name)
                                    .ok();
                                p.to_string()
                            } else {
                                ptr_reg.name.clone()
                            };
                            writeln!(out, "  store i64 {}, ptr {}", val.name, store_ptr).ok();
                        }
                        _ => {}
                    }
                }
                Statement::Term(Some(e)) | Statement::EndProgram(Some(e)) | Statement::Tail(e) => {
                    let val = self.emit_expr(out, e, "  ");
                    let name = format!("%t{}", self.fun.txn_counter);
                    self.fun.txn_counter += 1;
                    writeln!(out, "  {} = add i64 0, {}", name, val.name).ok();
                }
                Statement::Defer(body) => {
                    // 2026-08-09 (Phase 10): register cleanup on the fold's
                    // defer stack; flush_defer_cleanup emits it at loop exit.
                    // 2026-11-12 (H5 phase C): the stack carries the SOURCE
                    // body alongside the HIR lowering so the flush splices a
                    // declining native child.
                    self.fun
                        .defer_bodies
                        .push(super::super::context::DeferCleanupBody {
                            hir: crate::hir::lower_body_statements(body),
                            ast: body.clone(),
                        });
                    i += 1;
                    continue;
                }
                Statement::Mutex(body) => {
                    self.emit_countable_body(out, body, write_set, hoisted);
                    i += 1;
                    continue;
                }
                Statement::Guarded(cond, stmts) => {
                    // 2026-08-22 (Phase 6b dominance fix): a field written ONLY
                    // inside the guard yields a register defined on the then-
                    // path; the latch backedge and later guards must not cite
                    // it directly (clang: "does not dominate all uses"). At the
                    // merge block we insert one phi per conditionally-written
                    // field — [written, body] / [pre-value, fall-through] — and
                    // re-point pending_phi_backedge at the phi. Conditional
                    // last_val_temps entries are dropped instead (cross-guard
                    // reads reload via the normal paths; intra-guard chaining
                    // is untouched because the map is snapshotted, not cleared).
                    // 2026-08-22 (two-guard repro fix): the fall-through
                    // predecessor is a FRESHLY LABELED condition block — never
                    // the inherited cur_block, which may name a pre-loop guard
                    // merge from an earlier emission region (the two-guard task
                    // repro cited %guard.end49 as a loop-internal predecessor).
                    let pre_guard_block = format!(".cmgc{}", self.fun.txn_counter);
                    self.fun.txn_counter += 1;
                    // LLVM has no implicit fall-through: branch into the
                    // condition block unless the previous statement already
                    // terminated its block.
                    if !self.fun.terminated {
                        writeln!(out, "  br label %{}", pre_guard_block).ok();
                    }
                    self.fun.terminated = false;
                    writeln!(out, "{}:", pre_guard_block).ok();
                    self.fun.cur_block = Some(pre_guard_block.clone());
                    let mut lvt_before = self.fun.last_val_temps.clone();
                    let pending_before = self.fun.pending_phi_backedge.clone();
                    let cond_reg = self.emit_expr(out, cond, "  ");
                    let bool_reg = self.as_bool_reg(out, "  ", &cond_reg);
                    let body_label = format!(".cmgb{}", self.fun.txn_counter);
                    let next_label = format!(".cmgn{}", self.fun.txn_counter);
                    self.fun.txn_counter += 1;
                    writeln!(
                        out,
                        "  br i1 {}, label %{}, label %{}",
                        bool_reg, body_label, next_label
                    )
                    .ok();
                    writeln!(out, "{}:", body_label).ok();
                    // 2026-11-03: the merge phi below uses the body's ACTUAL
                    // final block. Seed cur_block with the body label so a
                    // body with no inline control flow resolves to `.cmgbN`
                    // (not the pre-guard block, which was a duplicate
                    // predecessor); inline CF advances it to the real block.
                    self.fun.cur_block = Some(body_label.clone());
                    self.emit_countable_body(out, stmts, write_set, hoisted);
                    // 2026-11-03: the body may have inserted inline control
                    // flow (arena bump/grow, when/match); the merge phi's
                    // predecessor is the body's ACTUAL final block, not the
                    // precomputed `body_label`. Capture it before the `br`
                    // below (same pattern as body_final/guard_pred).
                    let body_actual = self
                        .fun
                        .cur_block
                        .clone()
                        .unwrap_or_else(|| body_label.clone());
                    // Snapshot what the BODY wrote, keyed by field, BEFORE the
                    // merge phis (their inputs come from this block).
                    let mut written: Vec<(String, String)> = Vec::new();
                    for (f, v) in &self.fun.pending_phi_backedge {
                        if pending_before.get(f).map(|old| old != v).unwrap_or(true) {
                            written.push((f.clone(), v.clone()));
                        }
                    }
                    written.sort();
                    writeln!(out, "  br label %{}", next_label).ok();
                    writeln!(out, "{}:", next_label).ok();
                    for (f, v) in &written {
                        let Some(&idx) = self.ctx.field_index_map.get(f.as_str()) else {
                            continue;
                        };
                        let ty = self
                            .ctx
                            .field_types
                            .get(idx)
                            .cloned()
                            .unwrap_or_else(|| "i64".to_string());
                        let old_v = pending_before
                            .get(f)
                            .cloned()
                            .unwrap_or_else(|| "0".to_string());
                        let mrg = self.fun.next_reg_with_prefix("cmgm");
                        writeln!(
                            out,
                            "  {} = phi {} [ {}, %{} ], [ {}, %{} ]",
                            mrg, ty, v, body_actual, old_v, pre_guard_block
                        )
                        .ok();
                        self.fun.pending_phi_backedge.insert(f.clone(), mrg);
                        // 2026-11-10: last_val_temps wins over the backedge
                        // map on reads. A pre-guard cached value must not hide
                        // this merge phi, including after a post-false term.
                        // Retire with one SSA value environment for guards.
                        lvt_before.remove(f);
                        self.fun.last_val_types.remove(f);
                    }
                    // Drop conditionally-defined temporaries so later reads
                    // cannot cite a register from a non-dominating block.
                    self.fun.last_val_temps = lvt_before;
                    self.fun.cur_block = Some(next_label);
                }
                Statement::Block(stmts) => {
                    self.emit_countable_body(out, stmts, write_set, hoisted);
                }
                // 2026-08-22 (two-guard repro audit): free/keep fell into
                // `_ => {}` here — SILENTLY DROPPED in countable bodies. The
                // eager model has nothing to free at runtime, but the hint
                // must still flow through the standard emitter so any future
                // lowering sees it; silence would hide real semantics later.
                Statement::FreeHint(_) | Statement::KeepHint(_) | Statement::Yield => {
                    super::emit_stmt::emit_statement(self, out, stmt, "  ");
                }
                Statement::Expression(e) => {
                    // 2026-08-01 (A10): `<- &collection` discard — dispatch the
                    // ExtractFrom member call (self-bound pop), not just emit the
                    // address. Without it the pop never runs: a Stack's len never
                    // decrements and the next push overflows the buffer.
                    if let Expr::AddrOf(source) = e {
                        let strat = self
                            .find_extract_strategy(source)
                            .or_else(|| self.find_extract_strategy(e))
                            .cloned();
                        if let Some(op_def) = &strat {
                            if super::emit_stmt::emit_strategy_member_call(
                                self, out, "  ", source, op_def, None, None,
                            )
                            .is_none()
                            {
                                super::emit_stmt::emit_strategy_fn_call(
                                    self, out, "  ", source, op_def, None, None,
                                );
                            }
                        }
                        let _ = self.fun.gen_reg();
                    } else if matches!(e, Expr::Match(..)) {
                        // 2026-09-24 (BUGS.md statement-match routing): the
                        // engine's hand-rolled body walk has no Match arm — it
                        // fell into emit_expr → emit_match's EXPRESSION path,
                        // which the standard emitter bypasses for statement
                        // matches (emit_stmt.rs 2026-09-14 void-match routing).
                        // Delegate so the arm bodies run as statements via the
                        // .smt_* path (valueless arms, no result phi). To undo:
                        // delete this arm (restores expression-path emission).
                        super::emit_stmt::emit_statement(self, out, stmt, "  ");
                    } else {
                        self.emit_expr(out, e, "  ");
                    }
                }
                Statement::Match { .. } => {
                    // 2026-09-24 (BUGS.md statement-match routing): composite
                    // expansion (plugin/composite.rs) produces Statement::Match
                    // directly — the old `_ => {}` catch-all SILENTLY DROPPED
                    // it inside countable bodies. Delegate to the standard
                    // statement-match handler (.smt_* blocks). To undo: delete
                    // this arm (restores the silent drop).
                    super::emit_stmt::emit_statement(self, out, stmt, "  ");
                }
                Statement::ArrowAssign { .. } => {
                    // 2026-08-01 (Phase 4): the arrow (stream write, collection
                    // insert/extract, discard) — delegate to the standard emitter;
                    // the loop engine's hand-rolled body walker must not drop it.
                    super::emit_stmt::emit_statement(self, out, stmt, "  ");
                }
                // 2026-11-08 (P0, plan 2026-11-08-general-workstream): the
                // old `_ => {}` here SILENTLY DROPPED nested loops — a folded
                // max/min node emitted `ymax[j] = a[j*K]` and lost its
                // `foreach`. Every remaining executable form now delegates to
                // the standard statement emitter (the reference path), matching
                // the established fix pattern for FreeHint/KeepHint, statement-
                // match, and ArrowAssign. To undo: restore `_ => {}` (restores
                // the silent drop).
                Statement::Foreach { .. }
                | Statement::Break
                | Statement::Trap
                | Statement::Halt
                | Statement::Check(_)
                | Statement::Gate(_)
                | Statement::Wait(_)
                | Statement::Rollback(_)
                | Statement::SyncBlock(_)
                | Statement::Open(..)
                | Statement::TrgBinding { .. }
                | Statement::InlineAsm { .. } => {
                    super::emit_stmt::emit_statement(self, out, stmt, "  ");
                }
                // Bare term/endprogram (no value) keep the reference path's
                // control-flow semantics (the valued forms are handled above).
                // 2026-11-10: successful bare terms in internal folds publish
                // their carried state through the shared stop emitter before
                // returning; the ordinary loop-exit stores are bypassed there.
                Statement::Term(None) | Statement::EndProgram(None) => {
                    super::emit_stmt::emit_statement(self, out, stmt, "  ");
                }
                // Compile-time-only forms: no runtime effect in a kernel body.
                // (A bare typed `let` without an initializer is a declaration.)
                Statement::MetadataAssignment(..)
                | Statement::InlineDefn(_)
                | Statement::Let { expr: None, .. } => {}
            }
            i += 1;
        }
    }

    /// Emit a single guard statement (when cond { body } or term! -> print)
    /// as a simple if-block, without phi backedge tracking or field write sets.
    /// Suitable for outer loop guards and post-loop termination prints.
    fn emit_guard_block(&mut self, out: &mut String, stmt: &Statement, indent: &str) {
        match stmt {
            Statement::Guarded(cond, body) => {
                let cond_reg = self.emit_expr(out, cond, indent);
                let bool_reg = self.as_bool_reg(out, indent, &cond_reg);
                let body_label = format!(".ogb{}", self.fun.txn_counter);
                let next_label = format!(".ogn{}", self.fun.txn_counter);
                self.fun.txn_counter += 1;
                writeln!(
                    out,
                    "{}br i1 {}, label %{}, label %{}",
                    indent, bool_reg, body_label, next_label
                )
                .ok();
                writeln!(out, "{}:", body_label).ok();
                for s in body {
                    self.emit_guard_body_stmt(out, s, indent);
                }
                writeln!(out, "{}br label %{}", indent, next_label).ok();
                writeln!(out, "{}:", next_label).ok();
            }
            Statement::Expression(e) => {
                // 2026-09-24 (BUGS.md statement-match routing): statement-
                // position match uses the standard .smt_* path, not the
                // expression path (same rationale as the countable-body arm).
                // Term/EndProgram stay on emit_expr — they are VALUE positions.
                if matches!(e, Expr::Match(..)) {
                    super::emit_stmt::emit_statement(self, out, stmt, indent);
                } else {
                    self.emit_expr(out, e, indent);
                }
            }
            Statement::Term(Some(e)) | Statement::EndProgram(Some(e)) | Statement::Tail(e) => {
                self.emit_expr(out, e, indent);
            }
            Statement::ArrowAssign { .. } => {
                super::emit_stmt::emit_statement(self, out, stmt, indent);
            }
            Statement::Match { .. } => {
                // 2026-09-24 (BUGS.md statement-match routing): composite-
                // produced Statement::Match — delegate instead of the silent
                // `_ => {}` drop. To undo: delete this arm.
                super::emit_stmt::emit_statement(self, out, stmt, indent);
            }
            _ => {}
        }
    }

    /// Emit a single statement inside a guard body (Let → compute, Expression → call).
    fn emit_guard_body_stmt(&mut self, out: &mut String, stmt: &Statement, indent: &str) {
        match stmt {
            Statement::ArrowAssign { .. } => {
                // 2026-08-01 (Phase 4): the arrow — delegate to the standard
                // emitter so guard-body stream writes / collection ops survive.
                super::emit_stmt::emit_statement(self, out, stmt, indent);
            }
            Statement::Let {
                name,
                expr: Some(e),
                ..
            } => {
                let reg = self.emit_expr(out, e, indent);
                self.fun
                    .last_val_temps
                    .insert(name.clone(), reg.name.clone());
                self.fun.last_val_types.insert(name.clone(), reg.ty.clone());
                self.fun.let_bindings.insert(name.clone(), reg.name.clone());
                self.fun
                    .let_binding_types
                    .insert(name.clone(), reg.ty.clone());
                self.fun
                    .let_original_types
                    .insert(name.clone(), reg.ty.clone());
            }
            Statement::Expression(e) => {
                // 2026-09-24 (BUGS.md statement-match routing): a statement-
                // position match in a guard body must use the standard .smt_*
                // statement path (mirrors emit_stmt.rs 2026-09-14 and the
                // countable-body arm above) — the expression path would probe
                // valueless arms as Void. To undo: delegate back to emit_expr.
                if matches!(e, Expr::Match(..)) {
                    super::emit_stmt::emit_statement(self, out, stmt, indent);
                } else {
                    self.emit_expr(out, e, indent);
                }
            }
            Statement::Match { .. } => {
                // 2026-09-24 (BUGS.md statement-match routing): composite-
                // produced Statement::Match in a guard body — delegate instead
                // of the silent `_ => {}` drop. To undo: delete this arm.
                super::emit_stmt::emit_statement(self, out, stmt, indent);
            }
            Statement::Guarded(cond, body) => {
                self.emit_guard_block(out, stmt, indent);
            }
            Statement::Term(Some(e)) | Statement::EndProgram(Some(e)) | Statement::Tail(e) => {
                self.emit_expr(out, e, indent);
            }
            Statement::Assign(lhs, expr) => {
                let val = self.emit_expr(out, expr, indent);
                if let Expr::Identifier(n) = lhs {
                    self.fun.last_val_temps.insert(n.clone(), val.name.clone());
                    self.fun.last_val_types.insert(n.clone(), val.ty.clone());
                }
            }
            _ => {}
        }
    }

    /// Extract the field name from an assignment left-hand side.
    fn assign_target_name(lhs: &Expr) -> Option<String> {
        match lhs {
            Expr::Identifier(n) => Some(n.clone()),
            _ => None,
        }
    }
}

// ── 2026-09-07 (swan-song dominance fix) ────────────────────────────
//
// Collect the free identifiers of a pending post-hoist. Names that are state
// fields or constants resolve at the emission site (%State load / immediate);
// everything else is a body-local whose SSA register does not dominate the
// exit block — those names must bind through preheader-flushed allocas
// (FunctionContext.swan_song_locals consulted by the Statement::Let emitter).

fn collect_hoist_identifiers_expr_stmts(
    stmts: &[Statement],
    fields: &HashMap<String, usize>,
    constants: &std::collections::HashSet<String>,
    out: &mut std::collections::HashSet<String>,
) {
    for s in stmts {
        collect_hoist_identifiers_stmt(s, fields, constants, out);
    }
}

fn collect_hoist_identifiers_stmt(
    s: &Statement,
    fields: &HashMap<String, usize>,
    constants: &std::collections::HashSet<String>,
    out: &mut std::collections::HashSet<String>,
) {
    match s {
        Statement::Expression(e)
        | Statement::EndProgram(Some(e))
        | Statement::Term(Some(e))
        | Statement::Tail(e) => {
            collect_hoist_identifiers(e, fields, constants, out);
        }
        Statement::Let { expr: Some(e), .. } => {
            collect_hoist_identifiers(e, fields, constants, out);
        }
        _ => {}
    }
}

fn collect_hoist_identifiers(
    e: &Expr,
    fields: &HashMap<String, usize>,
    constants: &std::collections::HashSet<String>,
    out: &mut std::collections::HashSet<String>,
) {
    match e {
        Expr::Identifier(n) => {
            if !fields.contains_key(n) && !constants.contains(n) {
                out.insert(n.clone());
            }
        }
        Expr::BinaryOp(_, l, r) | Expr::Index(l, r) => {
            collect_hoist_identifiers(l, fields, constants, out);
            collect_hoist_identifiers(r, fields, constants, out);
        }
        Expr::UnaryOp(_, x) => collect_hoist_identifiers(x, fields, constants, out),
        Expr::Call(_, args, _) => {
            for a in args {
                collect_hoist_identifiers(a, fields, constants, out);
            }
        }
        Expr::Field(base, _) => collect_hoist_identifiers(base, fields, constants, out),
        Expr::MethodCall(recv, _, args, _) => {
            collect_hoist_identifiers(recv, fields, constants, out);
            for a in args {
                collect_hoist_identifiers(a, fields, constants, out);
            }
        }
        Expr::Reflect(recv, _, _) => collect_hoist_identifiers(recv, fields, constants, out),
        // 2026-09-07: the frontend swan-song hoist wraps the guard body as an
        // Expression(Block([...])) — walk the inner statements too
        // (async-ready-gate repro).
        Expr::Block(stmts) => {
            for s in stmts {
                collect_hoist_identifiers_stmt(s, fields, constants, out);
            }
        }
        _ => {}
    }
}

impl LlvmBackend {
    /// 2026-09-11 (buffered stdout): gated epilogue flush — see the
    /// has_stdout_flush field on the backend. 2026-09-25 (bug 12): pub(crate)
    /// — every main shape (all loop engines, not just the counter family)
    /// must flush the buffered stdout lane at its host exit.
    pub(crate) fn emit_stdout_flush_tail(&mut self, out: &mut String) {
        if self.has_stdout_flush {
            // 2026-10-17 (plain storage): the flush's signature follows its
            // needs-state verdict — stdout_buf/stdout_fill are plain, so the
            // chain (flush included) is stateless. A hardcoded `ptr %state`
            // here emitted a call whose signature MISMATCHED the stateless
            // definition (invalid IR the linker tolerated as UB).
            let mut args: Vec<&str> = Vec::new();
            if self.ctx.defn_takes_state("stdout_flush") {
                args.push("ptr %state");
            }
            if self.plain_context_active() && self.ctx.defn_takes_plain("stdout_flush") {
                args.push("ptr %plain");
            }
            writeln!(
                out,
                "  %__flush = call i64 @stdout_flush({})",
                args.join(", ")
            )
            .ok();
        }
    }
}

/// Emit the loop-backedge identity copy of `val` into `dst`.
///
/// 2026-11-17 (BUGS.md f16 store, second instance): every backedge copy was
/// `add {ty} 0, %val`. That is a valid copy for integers and INVALID for
/// floats — a carried `Float16` produced `add half 0, %t25`
/// ("integer/byte constant must have integer/byte type"), and the same idiom
/// on a `float` carries the integer zero. Type the zero to the field's own
/// width and use the floating opcode for floating types.
///
/// The rule is `fp_width`, not a name list: `half`, `float`, `double` and
/// `fp128` all take `fadd <ty> <typed-zero>, %v`.
/// The variant name of a statement, for diagnostics.
fn statement_kind(st: &crate::ast::Statement) -> &'static str {
    use crate::ast::Statement as S;
    match st {
        S::Let { .. } => "Let",
        S::Assign(..) => "Assign",
        S::ArrowAssign { .. } => "ArrowAssign",
        S::Expression(_) => "Expression",
        S::Guarded(..) => "Guarded",
        S::Block(_) => "Block",
        S::Foreach { .. } => "Foreach",
        S::Match { .. } => "Match",
        S::Term(_) => "Term",
        S::Tail(_) => "Tail",
        S::EndProgram(_) => "EndProgram",
        S::Break => "Break",
        S::Defer(_) => "Defer",
        _ => "Other",
    }
}

fn emit_carry_copy(out: &mut String, dst: &str, llvm_ty: &str, val: &str) {
    // A backedge rename must preserve every bit, including negative zero.
    writeln!(
        out,
        "  {dst} = select i1 true, {llvm_ty} {val}, {llvm_ty} {val}"
    )
    .ok();
}
