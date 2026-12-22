// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//! H3.2 — `defn_liveness` over typed HIR.
//!
//! Default emission analysis. The AST implementation remains an audit control for
//! emission-gating reachability with the same roots and the same shape-keyed
//! helper markings, reusing the single `intrinsic_helpers` table.

use super::expr::{HirExpr, HirExprKind, HirLiteral};
use super::program::{HirCallable, HirCallableKind, HirContract, HirProgram};
use super::stmt::{HirStmt, HirStmtKind};
use crate::analysis::defn_liveness::intrinsic_helpers;
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Default)]
pub struct DefnLiveness {
    pub live: HashSet<String>,
    pub keep_all: bool,
}

impl DefnLiveness {
    pub fn is_live(&self, name: &str) -> bool {
        self.keep_all || self.live.contains(name)
    }

    pub fn build(program: &HirProgram) -> DefnLiveness {
        Self::build_with_roots(program, &HashSet::new())
    }

    pub fn build_with_roots(program: &HirProgram, extra_roots: &HashSet<String>) -> DefnLiveness {
        let mut b = Builder::empty();
        b.index_program(program);
        b.seed_roots(program, extra_roots);
        b.drain();
        if cfg!(debug_assertions) || std::env::var_os("BRIEV_HIR_AUDIT").is_some() {
            b.verify_globals(program);
        }
        let result = DefnLiveness {
            live: b.live,
            keep_all: b.keep_all,
        };
        let missing = missing_explicit_export_roots(program, &result.live, result.keep_all);
        assert!(
            missing.is_empty(),
            "HIR defn liveness omitted explicit export root(s): {missing:?}"
        );
        result
    }
}

/// Explicit runtime definition export roots missing from `live`. Scan callables directly instead
/// of consulting `Builder::roots`, so an omitted seed cannot mask itself.
pub fn missing_explicit_export_roots<'a>(
    program: &'a HirProgram,
    live: &HashSet<String>,
    keep_all: bool,
) -> Vec<&'a str> {
    if keep_all {
        return Vec::new();
    }
    program
        .callables
        .iter()
        .filter(|c| {
            c.exported
                && !c.trait_default
                && !c.is_impl_fn
                && matches!(c.kind, HirCallableKind::Defn | HirCallableKind::MemberDefn)
        })
        .filter(|c| !live.contains(&c.name))
        .map(|c| c.name.as_str())
        .collect()
}

struct Builder<'a> {
    defns: HashMap<String, &'a [HirStmt]>,
    txns: HashMap<String, &'a [HirStmt]>,
    contracts: HashMap<String, &'a HirContract>,
    type_members: HashMap<String, Vec<String>>,
    member_bodies: HashMap<String, Vec<(&'a [HirStmt], Option<&'a HirContract>)>>,
    roots: HashSet<String>,
    live: HashSet<String>,
    keep_all: bool,
}

impl<'a> Builder<'a> {
    fn empty() -> Builder<'a> {
        Builder {
            defns: HashMap::new(),
            txns: HashMap::new(),
            contracts: HashMap::new(),
            type_members: HashMap::new(),
            member_bodies: HashMap::new(),
            roots: HashSet::new(),
            live: HashSet::new(),
            keep_all: false,
        }
    }

    /// Index every callable plus op-binding implementation fns.
    fn index_program(&mut self, program: &'a HirProgram) {
        for c in &program.callables {
            self.index_callable(c);
        }
        // 2026-11-05: op-binding implementation fns (`op Add: cstring_concat`)
        // join the owner type's member set, matching the AST index. Without
        // this, liveness misses binding fns on constructed types.
        for td in &program.type_defs {
            if td.binding_fns.is_empty() {
                continue;
            }
            self.type_members
                .entry(td.name.clone())
                .or_default()
                .extend(td.binding_fns.iter().cloned());
        }
    }

    /// Seed roots: global-initializer callees, always-stateful names,
    /// protocol binding fns, and caller-supplied extra roots.
    fn seed_roots(&mut self, program: &HirProgram, extra_roots: &HashSet<String>) {
        for g in &program.globals {
            if let Some(e) = &g.expr {
                let mut found = Vec::new();
                collect_call_names_expr(e, &mut found);
                self.roots.extend(found);
            }
        }
        for name in &program.always_stateful {
            self.roots.insert(name.clone());
        }
        self.roots
            .extend(program.protocol_binding_fns.iter().cloned());
        self.roots.extend(extra_roots.iter().cloned());
    }

    /// Liveness worklist drain.
    fn drain(&mut self) {
        let mut queue: Vec<String> = self.roots.iter().cloned().collect();
        while let Some(name) = queue.pop() {
            if !self.live.insert(name.clone()) {
                continue;
            }
            self.expand_callable(&name, &mut queue);
        }
        // 2026-12-21: audit the same indexed bodies in optimized builds on
        // request. Re-indexing by name here could check shadowed callables.
        if cfg!(debug_assertions) || std::env::var_os("BRIEV_HIR_AUDIT").is_some() {
            self.verify_live();
        }
    }

    fn verify_live(&self) {
        if self.keep_all {
            return;
        }
        for root in &self.roots {
            assert!(
                self.live.contains(root),
                "live closure is missing root `{root}`"
            );
        }
        for name in &self.live {
            self.verify_body(name);
        }
    }

    // 2026-12-22: inspect initializers independently of the seed set. A
    // missing seed is invisible to verify_live even with a complete drain.
    fn verify_globals(&self, program: &HirProgram) {
        if self.keep_all {
            return;
        }
        for g in &program.globals {
            if let Some(e) = &g.expr {
                super::walk::walk_expr(e, &mut |e| self.verify_call(&g.name, e));
            }
        }
    }

    fn verify_call(&self, name: &str, expr: &HirExpr) {
        let callee = match &expr.kind {
            HirExprKind::Call { callee, .. } => callee,
            HirExprKind::MethodCall { name, .. } => name,
            HirExprKind::Spawn { type_name, .. } => type_name,
            _ => return,
        };
        self.verify_target(name, callee);
    }

    fn verify_target(&self, name: &str, callee: &str) {
        if self.defns.contains_key(callee) || self.txns.contains_key(callee) {
            assert!(
                self.live.contains(callee),
                "live closure for `{name}` is missing call target `{callee}`"
            );
        }
    }

    fn verify_body(&self, name: &str) {
        // 2026-12-22: check implicit lowering edges independently of
        // walk_call. Initializer seeding has its own explicit-root policy.
        let mut check_call = |expr: &HirExpr| {
            self.verify_call(name, expr);
            if let HirExprKind::Call { callee, .. } = &expr.kind {
                for helper in intrinsic_helpers(callee) {
                    self.verify_target(name, helper);
                }
            }
        };
        if let Some(body) = self.defns.get(name).copied() {
            crate::hir::walk::walk_body(body, &mut check_call);
        }
        if let Some(body) = self.txns.get(name).copied() {
            crate::hir::walk::walk_body(body, &mut check_call);
        }
        let check_contract = |contract: &HirContract, visitor: &mut _| {
            for expr in contract.expressions() {
                crate::hir::walk::walk_expr(expr, visitor);
            }
        };
        if let Some(contract) = self.contracts.get(name) {
            check_contract(contract, &mut check_call);
        }
        for &(body, contract) in self.member_bodies.get(name).into_iter().flatten() {
            crate::hir::walk::walk_body(body, &mut check_call);
            if let Some(contract) = contract {
                check_contract(contract, &mut check_call);
            }
        }
    }

    /// Walk one live callable's bodies/contracts and enqueue call names.
    fn expand_callable(&mut self, name: &str, queue: &mut Vec<String>) {
        if let Some(body) = self.defns.get(name).copied() {
            self.walk_stmts(body, queue);
        }
        if let Some(body) = self.txns.get(name).copied() {
            self.walk_stmts(body, queue);
        }
        if let Some(c) = self.contracts.get(name).copied() {
            self.walk_contract(c, queue);
        }
        if let Some(entries) = self.member_bodies.get(name).cloned() {
            for (body, contract) in entries {
                self.walk_stmts(body, queue);
                if let Some(c) = contract {
                    self.walk_contract(c, queue);
                }
            }
        }
    }
    fn index_callable(&mut self, c: &'a HirCallable) {
        // 2026-11-05 (H4.1 sweep): the AST index never records trait defaults
        // in `defns`/`type_members`; the backend emits specialized copies under
        // mangled names and tracks their dependencies separately. Bare-name
        // calls to a default must not root it, or HIR over-approximates
        // (caught on byte_sink/trait_generics/net_stack).
        if c.trait_default {
            return;
        }
        // 2026-11-09 (H5 flip gate): the AST index never sees `impl` member
        // bodies (the pipeline merges/erases impls before the AST analysis;
        // dyn thunks and member dispatch inline them). Indexing them here made
        // `mark("greet")` root an impl body the AST never had, so HIR liveness
        // disagreed (dyn trait tests). Skip them to mirror the AST exactly.
        if c.is_impl_fn {
            return;
        }
        match c.kind {
            HirCallableKind::Transaction
            | HirCallableKind::MemberTransaction
            | HirCallableKind::IsrHandler => {
                self.index_txn(c);
            }
            HirCallableKind::Defn | HirCallableKind::MemberDefn => self.index_defn(c),
            HirCallableKind::CompileTimeDefn | HirCallableKind::CompileTimeTxn => {}
        }
    }

    fn index_txn(&mut self, c: &'a HirCallable) {
        // AST parity: Transaction items use `insert` (LAST wins), not or_insert.
        self.txns.insert(c.name.clone(), &c.body.statements);
        self.index_contract(c);
        if let Some(owner) = &c.owner {
            self.type_members
                .entry(owner.clone())
                .or_default()
                .push(c.name.clone());
        }
        self.member_bodies
            .entry(c.name.clone())
            .or_default()
            .push((&c.body.statements, c.contract.as_ref()));
        // A member txn is usage-rooted; only top-level reactive / lifecycle /
        // async txns seed roots (AST parity).
        if c.owner.is_none() {
            if c.is_reactive || c.is_isr || c.name.starts_with("__reset_") {
                self.roots.insert(c.name.clone());
            }
            if c.is_async {
                self.roots.insert("wait_for_trigger".into());
            }
        }
    }

    fn index_defn(&mut self, c: &'a HirCallable) {
        // AST parity: Definition items use `insert` (LAST wins), not or_insert.
        self.defns.insert(c.name.clone(), &c.body.statements);
        self.index_contract(c);
        if let Some(owner) = &c.owner {
            self.type_members
                .entry(owner.clone())
                .or_default()
                .push(c.name.clone());
        }
        // 2026-11-18 (HIR/AST defn-liveness drift, dir.bv): `defns` keeps one
        // body per bare name (last-wins), and a member and a top-level/exported
        // definition share that slot. Register the body here too whenever it
        // could lose the slot — for members (AST parity, 2026-10-15) AND for
        // exported defns, which the AST side lost until this change
        // (`export defn entries` vs `obj HashMap { defn entries }`).
        // `index_txn` already does this unconditionally.
        if c.owner.is_some() || c.exported {
            self.member_bodies
                .entry(c.name.clone())
                .or_default()
                .push((&c.body.statements, c.contract.as_ref()));
        }
        if c.exported {
            self.roots.insert(c.name.clone());
        }
    }

    fn index_contract(&mut self, c: &'a HirCallable) {
        if let Some(ct) = &c.contract {
            self.contracts.entry(c.name.clone()).or_insert(ct);
        }
    }

    fn mark(&self, name: &str, queue: &mut Vec<String>) {
        if self.defns.contains_key(name) || self.txns.contains_key(name) {
            queue.push(name.to_string());
        }
    }

    fn on_construction(&self, base: &str, queue: &mut Vec<String>) {
        if let Some(members) = self.type_members.get(base) {
            queue.extend(members.iter().cloned());
        }
    }

    fn root_task_event_family(&self, queue: &mut Vec<String>) {
        for h in [
            "briev_task_spawn_impl",
            "briev_task_cancel_impl",
            "briev_await_impl",
            "briev_event_alloc_impl",
            "briev_event_ready_impl",
            "briev_event_read_impl",
            "briev_event_fire_impl",
        ] {
            self.mark(h, queue);
        }
    }

    fn walk_contract(&mut self, c: &'a HirContract, queue: &mut Vec<String>) {
        self.walk_expr(&c.pre, queue);
        self.walk_expr(&c.post, queue);
        let Some(w) = &c.watchdog else { return };
        self.walk_expr(&w.condition, queue);
        if let Some(fb) = &w.fallback {
            self.walk_expr(fb, queue);
        }
        if let Some(of) = &w.on_fire {
            self.mark(&of.handler, queue);
        }
    }

    fn walk_stmts(&mut self, stmts: &'a [HirStmt], queue: &mut Vec<String>) {
        for s in stmts {
            self.walk_stmt(s, queue);
        }
    }

    fn mark_output(&self, target: &HirExpr, queue: &mut Vec<String>) {
        let HirExprKind::Identifier(name) = &target.kind else {
            return;
        };
        match name.as_str() {
            "#StdOut" => {
                for h in intrinsic_helpers("Print#") {
                    self.mark(h, queue);
                }
                self.mark("print_str", queue);
            }
            "#StdErr" => self.mark("eprint_str", queue),
            _ => {}
        }
    }

    fn walk_stmt(&mut self, stmt: &'a HirStmt, queue: &mut Vec<String>) {
        match &stmt.kind {
            HirStmtKind::ArrowAssign { target, value, .. } => {
                if let Some(t) = target {
                    self.mark_output(t, queue);
                    self.walk_expr(t, queue);
                }
                self.walk_expr(value, queue);
            }
            HirStmtKind::EndProgram(maybe_e) => {
                self.mark("exit_prog", queue);
                if let Some(e) = maybe_e {
                    self.walk_expr(e, queue);
                }
            }
            HirStmtKind::Foreach { list, body, .. } => {
                self.mark("briev_str_next_char", queue);
                self.walk_expr(list, queue);
                self.walk_stmts(body, queue);
            }
            HirStmtKind::FreeHint(_) => {
                self.mark("rt_free", queue);
                self.mark("briev_task_cancel_impl", queue);
            }
            HirStmtKind::TempTransfer { expr: e, .. } | HirStmtKind::LetInsert { expr: e, .. } => {
                self.walk_expr(e, queue)
            }
            HirStmtKind::Let { expr: Some(e), .. } => self.walk_expr(e, queue),
            HirStmtKind::Assign(l, r) => {
                self.walk_expr(l, queue);
                self.walk_expr(r, queue);
            }
            HirStmtKind::Term(Some(e)) | HirStmtKind::Tail(e) | HirStmtKind::Check(e) => {
                self.walk_expr(e, queue)
            }
            HirStmtKind::Guarded(cond, body) => {
                self.walk_expr(cond, queue);
                self.walk_stmts(body, queue);
            }
            HirStmtKind::Gate(e) | HirStmtKind::Wait(e) | HirStmtKind::Expression(e) => {
                self.walk_expr(e, queue)
            }
            HirStmtKind::Block(body)
            | HirStmtKind::Defer(body)
            | HirStmtKind::Mutex(body)
            | HirStmtKind::SyncBlock(body) => self.walk_stmts(body, queue),
            HirStmtKind::Match { expr, arms } => {
                self.walk_expr(expr, queue);
                for a in arms {
                    a.patterns.iter().for_each(|p| self.walk_pattern(p, queue));
                    self.walk_stmts(&a.body, queue);
                }
            }
            HirStmtKind::Rollback(Some(e)) => self.walk_expr(e, queue),
            HirStmtKind::TrgBinding { instance, .. } => self.walk_expr(instance, queue),
            HirStmtKind::Open(l, r) => {
                self.walk_expr(l, queue);
                self.walk_expr(r, queue);
            }
            HirStmtKind::MetadataAssignment(_, value) => {
                let mut names = Vec::new();
                crate::analysis::defn_liveness::collect_binding_fns(value, &mut names);
                names.iter().for_each(|name| self.mark(name, queue));
            }
            HirStmtKind::Other(_) => self.keep_all = true,
            HirStmtKind::Let { expr: None, .. }
            | HirStmtKind::Term(None)
            | HirStmtKind::Rollback(None)
            | HirStmtKind::ReleaseOwned { .. }
            | HirStmtKind::Break
            | HirStmtKind::Trap
            | HirStmtKind::Halt
            | HirStmtKind::Yield
            | HirStmtKind::KeepHint(_)
            | HirStmtKind::InlineAsm { .. }
            | HirStmtKind::InlineDefn(_) => {}
        }
    }

    fn walk_pattern(&mut self, pattern: &'a super::pattern::HirPattern, queue: &mut Vec<String>) {
        use super::pattern::HirPatternKind::*;
        match &pattern.kind {
            Literal(e) => self.walk_expr(e, queue),
            Range(a, b) | RangeInclusive(a, b) => {
                self.walk_expr(a, queue);
                self.walk_expr(b, queue);
            }
            EnumVariant(_, children) | Tuple(children) | Multi(children) => {
                for child in children {
                    self.walk_pattern(child, queue);
                }
            }
            Wildcard | Binding(_) | TypedBinding(..) => {}
        }
    }

    fn walk_expr(&mut self, expr: &'a HirExpr, queue: &mut Vec<String>) {
        match &expr.kind {
            HirExprKind::Call { callee, args, .. } => self.walk_call(callee, args, queue),
            HirExprKind::MethodCall {
                receiver,
                name,
                args,
                ..
            } => self.walk_method_call(receiver, name, args, queue),
            HirExprKind::PluginIntercept { args, receiver, .. } => {
                self.walk_lists(args, queue);
                if let Some(r) = receiver {
                    self.walk_expr(r, queue);
                }
            }
            HirExprKind::Spawn {
                type_name, args, ..
            } => self.walk_spawn(type_name, args, queue),
            HirExprKind::Reflect {
                receiver,
                name,
                kind,
            } => self.walk_reflect(receiver, name, *kind, queue),
            HirExprKind::Binary { op, left, right } => self.walk_binary(*op, left, right, queue),
            HirExprKind::Index(obj, idx) => self.walk_index(obj, idx, queue),
            HirExprKind::Slice {
                array,
                start,
                end,
                stride,
            } => self.walk_slice(array, (start, end, stride), queue),
            HirExprKind::StructLiteral {
                type_name,
                fields,
                specs,
            } => {
                self.on_construction(type_name, queue);
                for (_, e) in fields.iter().chain(specs) {
                    self.walk_expr(e, queue);
                }
            }
            HirExprKind::Cast { inner, to, .. } => self.walk_cast(inner, to, queue),
            HirExprKind::Unary { inner, .. }
            | HirExprKind::IsType { inner, .. }
            | HirExprKind::Deref(inner)
            | HirExprKind::AddrOf(inner)
            | HirExprKind::Consume(inner)
            | HirExprKind::Await(inner)
            | HirExprKind::Field {
                receiver: inner, ..
            }
            | HirExprKind::Lambda { body: inner, .. } => self.walk_expr(inner, queue),
            HirExprKind::Within(start, end) | HirExprKind::Range { start, end, .. } => {
                self.walk_expr(start, queue);
                self.walk_expr(end, queue);
            }
            HirExprKind::Block(stmts) => self.walk_stmts(stmts, queue),
            HirExprKind::If {
                condition,
                then_branch,
                else_branch,
            } => {
                self.walk_expr(condition, queue);
                self.walk_expr(then_branch, queue);
                if let Some(e) = else_branch {
                    self.walk_expr(e, queue);
                }
            }
            HirExprKind::Match { scrutinee, arms } => {
                self.walk_expr(scrutinee, queue);
                for a in arms {
                    self.walk_pattern(&a.pattern, queue);
                    if let Some(g) = &a.guard {
                        self.walk_expr(g, queue);
                    }
                    self.walk_expr(&a.body, queue);
                }
            }
            HirExprKind::Tuple(items) | HirExprKind::List(items) => self.walk_lists(items, queue),
            HirExprKind::Other(_) => self.keep_all = true,
            HirExprKind::Literal(_)
            | HirExprKind::Identifier(_)
            | HirExprKind::Wildcard
            | HirExprKind::UnitLiteral { .. }
            | HirExprKind::Exists(_)
            | HirExprKind::FormattingAnnotation(_) => {}
        }
    }

    fn walk_call(&mut self, callee: &str, args: &'a [HirExpr], queue: &mut Vec<String>) {
        self.mark(callee, queue);
        self.on_construction(callee, queue);
        for h in intrinsic_helpers(callee) {
            self.mark(h, queue);
        }
        if callee == "Asm#" {
            self.mark_asm_words(args.get(1), queue);
        }
        for a in args {
            self.walk_expr(a, queue);
        }
    }

    /// `Asm#` text literal: mark identifier-shaped words as call names.
    fn mark_asm_words(&mut self, arg: Option<&'a HirExpr>, queue: &mut Vec<String>) {
        let Some(HirExpr {
            kind: HirExprKind::Literal(HirLiteral::Bytes(t)),
            ..
        }) = arg
        else {
            return;
        };
        let text = String::from_utf8_lossy(t);
        let mut words: Vec<String> = Vec::new();
        let mut word = String::new();
        for ch in text.chars() {
            if ch.is_alphanumeric() || ch == '_' {
                word.push(ch);
            } else if !word.is_empty() {
                words.push(std::mem::take(&mut word));
            }
        }
        if !word.is_empty() {
            words.push(word);
        }
        for w in words {
            self.mark(&w, queue);
        }
    }

    fn walk_method_call(
        &mut self,
        receiver: &'a HirExpr,
        name: &str,
        args: &'a [HirExpr],
        queue: &mut Vec<String>,
    ) {
        self.mark(name, queue);
        self.walk_expr(receiver, queue);
        for a in args {
            self.walk_expr(a, queue);
        }
    }

    fn walk_lists(&mut self, items: &'a [HirExpr], queue: &mut Vec<String>) {
        for e in items {
            self.walk_expr(e, queue);
        }
    }

    fn walk_spawn(&mut self, type_name: &str, args: &'a [HirExpr], queue: &mut Vec<String>) {
        self.mark(type_name, queue);
        self.mark("briev_task_spawn_impl", queue);
        self.on_construction(type_name, queue);
        self.root_task_event_family(queue);
        for a in args {
            self.walk_expr(a, queue);
        }
    }

    fn walk_reflect(
        &mut self,
        receiver: &'a HirExpr,
        name: &str,
        kind: crate::ast::ReflectKind,
        queue: &mut Vec<String>,
    ) {
        // 2026-11-21 (wave-9, one caret): the AST twin dispatches by property
        // NAME — the runtime/compile-time tags no longer track the spelling.
        // Mirror it exactly; the debug parity assert at backend/mod.rs:647
        // fails on drift.
        match name {
            // Closed value inspections (cannot resolve a callable by name):
            // walk the receiver only — same closed set as the AST twin.
            // Anything else keep-all.
            "Size" | "Bytes" | "Alignment" | "Type" | "Length" | "Ptr" | "Ready"
            | "StorageClass" => self.walk_expr(receiver, queue),
            _ => self.keep_all = true,
        }
    }

    fn walk_binary(
        &mut self,
        op: crate::ast::BinaryOpKind,
        left: &'a HirExpr,
        right: &'a HirExpr,
        queue: &mut Vec<String>,
    ) {
        self.mark("briev_str_eq", queue);
        self.mark("rt_free", queue);
        if matches!(op, crate::ast::BinaryOpKind::Add) {
            self.mark("coll_resize", queue);
        }
        self.walk_expr(left, queue);
        self.walk_expr(right, queue);
    }

    fn walk_index(&mut self, obj: &'a HirExpr, idx: &'a HirExpr, queue: &mut Vec<String>) {
        for h in [
            "briev_mask_select",
            "briev_mask_select64",
            "briev_mask_select_i8mask",
            "briev_mask_select64_i8mask",
            "briev_mask_select_f32",
            "briev_mask_select_f32_i8mask",
        ] {
            self.mark(h, queue);
        }
        self.walk_expr(obj, queue);
        self.walk_expr(idx, queue);
    }

    fn walk_slice(
        &mut self,
        array: &'a HirExpr,
        bounds: (
            &'a Option<Box<HirExpr>>,
            &'a Option<Box<HirExpr>>,
            &'a Option<Box<HirExpr>>,
        ),
        queue: &mut Vec<String>,
    ) {
        let (start, end, stride) = bounds;
        self.mark("briev_slice_range64", queue);
        self.mark("briev_slice_range_f32", queue);
        self.mark("briev_str_substr", queue);
        self.walk_expr(array, queue);
        for opt in [start, end, stride] {
            if let Some(e) = opt {
                self.walk_expr(e, queue);
            }
        }
    }

    fn walk_cast(&mut self, inner: &'a HirExpr, to: &crate::ast::Type, queue: &mut Vec<String>) {
        if matches!(to, crate::ast::Type::Custom(n) if n == "String") {
            for h in [
                "int_to_str",
                "uint_to_str",
                "bool_to_str",
                "float_to_str",
                "char_to_str",
            ] {
                self.mark(h, queue);
            }
        }
        self.walk_expr(inner, queue);
    }
}

/// Seed initializer callees, including UFCS and constructor names. The
/// worklist expands bodies only after all definitions have been indexed.
fn collect_call_names_expr(expr: &HirExpr, out: &mut Vec<String>) {
    super::expr_walk::walk_expr(expr, &mut |e| match &e.kind {
        HirExprKind::Call { callee: name, .. }
        | HirExprKind::MethodCall { name, .. }
        | HirExprKind::Spawn {
            type_name: name, ..
        }
        | HirExprKind::StructLiteral {
            type_name: name, ..
        } => out.push(name.clone()),
        _ => {}
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lower(src: &str) -> HirProgram {
        let tokens = crate::lexer::tokenize(src).unwrap();
        let items = crate::parser::Parser::new(tokens, src)
            .parse_program()
            .unwrap();
        crate::hir::lower_program(&items)
    }

    #[test]
    #[should_panic(expected = "live closure is missing root `root`")]
    fn dropped_root_fails_live_closure_check() {
        let program = lower("");
        let mut b = Builder::empty();
        b.index_program(&program);
        let roots = HashSet::from(["root".to_string()]);
        b.seed_roots(&program, &roots);
        b.drain();
        assert!(b.live.contains("root"));
        b.live.remove("root");
        b.verify_live();
    }

    #[test]
    #[should_panic(expected = "live closure for `middle` is missing call target `callee`")]
    fn dropped_callee_fails_live_closure_check() {
        let program = lower(
            "defn caller() -> Int { term middle(); };\ndefn middle() -> Int { term callee(); };\ndefn callee() -> Int { term 1; };\n",
        );
        let mut b = Builder::empty();
        b.index_program(&program);
        let roots = HashSet::from(["caller".to_string()]);
        b.seed_roots(&program, &roots);
        b.drain();
        assert!(b.live.contains("middle"));
        assert!(b.live.contains("callee"));
        b.live.remove("callee");
        b.verify_live();
    }

    #[test]
    #[should_panic(expected = "live closure for `answer` is missing call target `useful`")]
    fn dropped_initializer_seed_fails_live_closure_check() {
        let program = lower(
            "defn useful() -> Int { term 42; };
let answer: Int = useful();
",
        );
        let mut b = Builder::empty();
        b.index_program(&program);
        b.seed_roots(&program, &HashSet::new());
        assert!(b.roots.remove("useful"));
        b.drain();
        b.verify_globals(&program);
    }

    #[test]
    #[should_panic(expected = "live closure for `caller` is missing call target `print_int`")]
    fn hidden_edges_include_intrinsic_helpers() {
        let program = lower(
            "defn print_int(v: Int) -> Int { term v; };
defn caller() -> Int { Print#(1); term 1; };
",
        );
        let mut b = Builder::empty();
        b.index_program(&program);
        b.seed_roots(&program, &HashSet::from(["caller".to_string()]));
        b.drain();
        assert!(b.live.remove("print_int"));
        assert!(!b.roots.contains("print_int"));
        b.verify_live();
    }

    #[test]
    fn guard_only_dependency() {
        for entry in [
            "defn caller(n: Int) -> Int { term match n { value when useful(value) => 1, _ => 0 }; };",
            "let answer: Int = match 3 { value when useful(value) => 1, _ => 0 };",
        ] {
            let src = format!(
                "defn useful(v: Int) -> Bool {{ term v > 0; }};
defn unused() -> Int {{ term 42; }};
{entry}
"
            );
            let tokens = crate::lexer::tokenize(&src).unwrap();
            let items = crate::parser::Parser::new(tokens, &src)
                .parse_program()
                .unwrap();
            let program = crate::hir::lower_program(&items);
            let ast = crate::analysis::defn_liveness::DefnLiveness::build_with_roots(
                &items,
                &HashSet::from(["caller".to_string()]),
            );
            let live =
                DefnLiveness::build_with_roots(&program, &HashSet::from(["caller".to_string()]));
            assert_eq!(live.live, ast.live);
            assert!(live.is_live("useful"), "{entry}");
            assert!(!live.is_live("unused"), "{entry}");
        }
    }
}
