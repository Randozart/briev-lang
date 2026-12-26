// ── Interpreter — Value, VirtualHeap, Re-exports ───────────────────────
// 2026-07-12: Phase 3.0 — Bits-only Value, sandboxed VirtualHeap.
// Value::Bits(Vec<u8>) is the ONLY program-value variant for program data.
// Meta-objects (Defn, Expr, etc.) are compiler-internal and never
// reach user code.
//
// 2026-07-14: Re-added List/Enum/Instance/HashMap variants for FFI bridge
// code that marshals structured types between native libraries and the
// interpreter. These are FFI-only — no interpreter eval path produces them.
//
// 2026-07-28: Phase B.1 — Added function registry, load_program(),
// lookup_function(), and call_function() for derivation assertion
// verification. Functions are stored by name and called with raw Value
// arguments via a frame save/restore pattern.
//
// 2026-08-06: Phase 17 (Slice A) — semantic-value migration start. Fold the
// ad-hoc Int/Float/Bool/Char variants into the single `Atom` category and
// drop Enum/Instance/HashMap/Defn, which had no live users (their consumers
// were orphaned features/* modules and PropertyValue false positives). The
// remaining surface (Bits, Atom, Void, Ref, Constructor, List) is the first
// step toward the SPEC 2.2 generic model: atoms, bits, products, sums,
// references, closures, void. Undo: re-introduce per-kind variants only if a
// consumer needs the extra type safety; nothing outside interpreter/derive
// pattern-matches the atom category.

pub mod casts;
mod cells;
mod eval;
mod ffi;
mod intrinsics;
mod limits;

pub use cells::*;
pub use eval::*;
pub use ffi::*;
pub use intrinsics::*;
pub use limits::*;

/// 2026-12-19 (#289 Slice 1): `Print#` and the interpreter print macros route
/// through the active `OutputSink`. Native runs keep stdout; the browser
/// kernel installs a bounded strict-UTF-8 sink.
pub(crate) fn emit_output_text(text: &str) -> Result<(), RuntimeError> {
    crate::host::with_output_sink(|sink| sink.write_text(text)).map_err(RuntimeError::HeapError)
}

pub(crate) fn emit_output_bytes(bytes: &[u8]) -> Result<(), RuntimeError> {
    crate::host::with_output_sink(|sink| sink.write_bytes(bytes)).map_err(RuntimeError::HeapError)
}

use crate::ast::*;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

/// FFI files import RuntimeError from crate::interpreter.
pub use crate::errors::RuntimeError;

/// Which callable kind a registry entry is — decides the dispatch shape.
/// 2026-10-16 (term-semantics plan §1): a `txn` converges (its body
/// re-runs until the postcondition holds); a `defn` is linear (runs once,
/// P-gated bare terms live in the lowered body). The reference must match
/// codegen (Rule 5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FnKind {
    Defn,
    Txn,
}

/// 2026-07-28: Record for a parsed function definition stored in the
/// interpreter's function registry.
#[derive(Debug, Clone)]
pub struct FunctionDef {
    pub name: String,
    pub parameters: Vec<String>,
    /// 2026-11-19 (issue #137): the declared parameter and return types.
    /// The interpreter is dynamically typed inside a body, but the WIDTH
    /// of a float binding is a static fact — a parameter annotated
    /// `Float32` receives a binary32-stored value, a `Float32` return
    /// narrows the term value. `None` return = untyped/void.
    pub param_types: Vec<crate::ast::Type>,
    pub return_type: Option<crate::ast::Type>,
    /// Bare `term;` sites are ALREADY P-gated here (lowered once at
    /// registration — 2026-10-16 term-semantics plan §1).
    pub body: Vec<Statement>,
    /// 2026-10-05 (callable-txn convergence): a `txn` converges — its body
    /// re-runs until the postcondition holds (BUGS.md "callable txn"
    /// 2392/2423, SPEC §1776); the pre gates each entry. Kept for BOTH
    /// kinds since 2026-10-16: a defn's post feeds the term-site P-gate
    /// lowering (the defn itself stays linear via `kind`).
    pub contract: Option<crate::ast::Contract>,
    pub kind: FnKind,
    /// Names copied from the caller's dynamic scope when this callable runs.
    /// The reference interpreter used to clone the complete binding map on
    /// every call; dependency-scoped copies preserve dynamic lookup while
    /// avoiding an O(global-state) copy per call.
    pub binding_deps: std::sync::Arc<Vec<String>>,
}

impl FunctionDef {
    /// 2026-10-16 (term-semantics plan §1, DRY Rule 17): the ONE
    /// construction path for registry entries — bare `term;` is lowered
    /// against the item's post at registration, contracts are kept for
    /// both kinds (a defn's post feeds the term-site gate; a txn's also
    /// drives the convergence loop), and the kind records the shape.
    pub fn from_defn(d: &Definition) -> Self {
        let body = eval::lower_bare_terms(&d.body, &d.contract.post_condition);
        let contract = Some(d.contract.clone());
        let binding_deps = std::sync::Arc::new(
            collect_direct_binding_dependencies(&body, contract.as_ref()).names,
        );
        FunctionDef {
            name: d.name.clone(),
            parameters: d.parameters.iter().map(|(n, _)| n.clone()).collect(),
            param_types: d.parameters.iter().map(|(_, t)| t.clone()).collect(),
            return_type: d.output_type.as_ref().and_then(output_type_single),
            body,
            contract,
            kind: FnKind::Defn,
            binding_deps,
        }
    }

    /// 2026-12-23: registration path for a loaded `defn`, resolving a
    /// reference-only `:=` derivation into its call body so direct AST
    /// loading agrees with the native frontend rewrite. Keep `from_defn` as
    /// the pure AST conversion for callers that do not have a callable scope.
    fn from_loaded_defn(d: &Definition, callables: &HashSet<String>) -> Self {
        let mut def = Self::from_defn(d);
        if let Some(body) = derived_body_for(d, callables) {
            def.body = body;
            def.binding_deps = std::sync::Arc::new(
                collect_direct_binding_dependencies(&def.body, def.contract.as_ref()).names,
            );
        }
        def
    }

    /// Recompute the direct dynamic-scope dependencies from the current body
    /// and contract. Used by manual test/embedding constructors before the
    /// interpreter's whole-program transitive finalization.
    pub fn refresh_binding_deps(&mut self) {
        self.binding_deps = std::sync::Arc::new(
            collect_direct_binding_dependencies(&self.body, self.contract.as_ref()).names,
        );
    }

    pub fn from_txn(t: &Transaction) -> Self {
        let body = eval::lower_bare_terms(&t.body, &t.contract.post_condition);
        let contract = Some(t.contract.clone());
        let binding_deps = std::sync::Arc::new(
            collect_direct_binding_dependencies(&body, contract.as_ref()).names,
        );
        FunctionDef {
            name: t.name.clone(),
            parameters: t.parameters.iter().map(|(n, _)| n.clone()).collect(),
            param_types: t.parameters.iter().map(|(_, t)| t.clone()).collect(),
            return_type: t.output_type.as_ref().and_then(output_type_single),
            body,
            contract,
            kind: FnKind::Txn,
            binding_deps,
        }
    }
}

/// 2026-11-19 (issue #137): the single declared return type of an
/// `OutputType`, when it is `Single` — the shape a defn's `-> T` spells.
/// Unions/tuples/arrays have no single float width to thread.
fn output_type_single(o: &crate::ast::OutputType) -> Option<crate::ast::Type> {
    match o {
        crate::ast::OutputType::Single(t) => Some(t.clone()),
        _ => None,
    }
}

/// Direct dynamic-scope names referenced by one callable body/contract, plus
/// callee/method names used to compute the transitive closure in `load_program`.
struct DirectBindingDependencies {
    names: Vec<String>,
    calls: Vec<String>,
    methods: Vec<String>,
}

fn collect_direct_binding_dependencies(
    body: &[Statement],
    contract: Option<&Contract>,
) -> DirectBindingDependencies {
    let mut names = std::collections::BTreeSet::new();
    let mut calls = std::collections::BTreeSet::new();
    let mut methods = std::collections::BTreeSet::new();
    let mut visit = |expr: &Expr| match expr {
        Expr::Identifier(name) => {
            names.insert(name.clone());
        }
        Expr::Call(name, _, _) => {
            // The callee may be a function (transitive deps) or a closure held
            // in a binding (the name itself must be copied into the callee).
            names.insert(name.clone());
            calls.insert(name.clone());
        }
        Expr::MethodCall(_, name, _, _) => {
            methods.insert(name.clone());
        }
        Expr::Cast(_, ty) => {
            for lane in eval::implicit_cast_lanes(ty) {
                names.insert((*lane).to_string());
                calls.insert((*lane).to_string());
            }
        }
        _ => {}
    };
    crate::ast::visit::walk_stmts(body, &mut visit);
    if let Some(contract) = contract {
        crate::ast::visit::walk_contract(contract, &mut visit);
    }
    DirectBindingDependencies {
        names: names.into_iter().collect(),
        calls: calls.into_iter().collect(),
        methods: methods.into_iter().collect(),
    }
}

/// 2026-12-23: the derived body for one loaded `defn`, if it has no authored
/// body and its `:=` chain names a callable in the top-level scope.
fn derived_body_for(d: &Definition, callables: &HashSet<String>) -> Option<Vec<Statement>> {
    crate::analysis::desugar::derived_defn_call_body(d, |name| callables.contains(name))
}

/// 2026-08-22 (Phase 7b, SPEC §9.5): an obj's PORT/FIELD surface for the
/// interpreter's spawn constructor.
#[derive(Debug, Clone, Default)]
pub struct ObjShape {
    pub ports_in: Vec<(String, crate::ast::Type)>,
    pub ports_out: Vec<(String, crate::ast::Type)>,
    pub fields: Vec<(String, crate::ast::Type)>,
}

/// Compatibility struct bridging old Interpreter-based code to the new
/// function-based eval API. The old `Interpreter` had `state`, `prior_state`,
/// `heap`, `eval_expr()`, and `exec_stmt()`. This shim preserves that API
/// while delegating to the standalone `eval_expr`/`eval_statement` functions.
/// 2026-07-14: Added for reactor.rs and feature code compatibility.
///
/// 2026-07-28: Phase B.1 — Added `functions` registry for call_function().
#[derive(Debug, Clone)]
pub struct Interpreter {
    pub state: HashMap<String, Value>,
    pub prior_state: HashMap<String, Value>,
    pub heap: VirtualHeap,
    /// 2026-07-28: Phase B.1 — Function definitions loaded from the program.
    /// Keyed by function name, used by call_function() for assertion verification.
    pub functions: HashMap<String, FunctionDef>,
    /// 2026-08-09 (init kind, Phase 2): runtime-seeded invariant names. Set by
    /// `load_program` when it seeds each `TopLevel::Init`; reads resolve via
    /// `state`, and a later write to one is a `RuntimeError::ImmutableInit`.
    pub init_names: std::collections::HashSet<String>,
    /// 2026-08-22 (Phase 7b, SPEC §9.5): obj shapes for port-aware spawn —
    /// inputs bind at construction, outputs get fresh slots, plain fields
    /// default. Registered from TypeDef items carrying ports.
    pub objs: HashMap<String, ObjShape>,
    /// 2026-08-23 (enum-construction plan): variant_name → enum_name.
    /// A call naming a variant CONSTRUCTS a Sum value.
    pub variants: HashMap<String, String>,

    /// 2026-08-09 (Phase 10): `defer { ... }` cleanup stack — bodies pushed by
    /// `exec_stmt(Defer)` and flushed LIFO on term/rollback/endprogram. The
    /// reference semantics: cleanup runs exactly once per registered defer,
    /// even when the enclosing firing rolls back.
    pub defer_stack: Vec<Vec<Statement>>,

    /// 2026-08-23 (async scheduler Phase A1, SPEC §12.2): task table.
    /// Every `spawn defn(...)` registers an entry; the handle flows through
    /// await/free/keep which consume it linearly. In the eager reference
    /// model tasks run to completion at spawn — the table provides the
    /// bookkeeping that coroutine scheduling (Phase A2) will sit on.
    pub task_table: HashMap<u64, TaskEntry>,
    next_task_id: u64,
}

/// 2026-08-23 (async scheduler Phase A1): a single spawned task's lifecycle
/// record. Status transitions: Running → Done (normal) or Cancelled (free).
#[derive(Debug, Clone)]
pub struct TaskEntry {
    pub id: u64,
    pub fn_name: String,
    pub status: TaskStatus,
    /// Eager model: the result is set at spawn. Lazy model (Phase A2):
    /// result is None until await triggers execution.
    pub result: Option<Value>,
    /// 2026-08-23 (Phase A2): the captured call bindings for lazy execution.
    /// Set at spawn; consumed by the first `await`.
    pub pending_args: Option<Vec<Value>>,
    /// 2026-08-23 (Phase A3): body segments split at `yield;` checkpoints.
    /// Segment N runs on scheduling pass N. Empty for zero-yield tasks
    /// (single segment = whole body).
    pub segments: Vec<Vec<Statement>>,
    /// Which segment executes next.
    pub current_segment: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub enum TaskStatus {
    /// Lazy model: spawned but not yet executed — awaiting triggers it.
    Ready,
    /// Phase A3: partially executed — yielded at a checkpoint, more segments remain.
    Yielded,
    /// 2026-08-26 (Phase B): blocked reading an unready event port. Invisible
    /// to `collect_runnable` until a fire on the awaited slot re-marks it
    /// `Ready` (level-triggered wake, SPEC §12.2).
    Waiting,
    /// Task ran to completion.
    Done,
    /// `free task` was called before execution — cancelled, never runs.
    Cancelled,
}

impl Interpreter {
    pub fn new() -> Self {
        Interpreter {
            state: HashMap::new(),
            prior_state: HashMap::new(),
            heap: VirtualHeap::new(),
            functions: HashMap::new(),
            init_names: std::collections::HashSet::new(),
            objs: HashMap::new(),
            variants: HashMap::new(),
            defer_stack: Vec::new(),
            task_table: HashMap::new(),
            next_task_id: 0,
        }
    }

    /// 2026-07-28: Phase B.1 — Load all definitions and transactions from
    /// a parsed program into the function registry for call_function().
    pub fn load_program(&mut self, program: &[TopLevel]) {
        // Derivation references resolve in the top-level callable scope (the
        // same scope a member body sees), computed before any registration.
        let derived_callables = crate::analysis::desugar::top_level_callable_names(program);
        // 2026-08-22 (Phase 5b): impl bodies become callables under the
        // qualified key `Concrete::fn_name` for dyn member dispatch. Whether
        // the receiver threads as the first argument is decided AT THE CALL
        // by arity (params == args+1 ⇒ receiver-first), matching the trait's
        // Self-first convention checked statically.
        // 2026-08-22 (Phase 7b, SPEC §9.5): register OBJ SHAPES (ports +
        // fields) and their member functions under `Type::member` so spawn
        // constructs instances and method calls dispatch to bodies.
        let mut registered_objs: HashMap<String, ObjShape> = HashMap::new();
        for item in program {
            if let TopLevel::TypeDef(td) = item {
                if td.ports_in.is_empty() && td.ports_out.is_empty() && td.body.members.is_empty() {
                    continue;
                }
                let shape = ObjShape {
                    ports_in: td.ports_in.clone(),
                    ports_out: td.ports_out.clone(),
                    fields: td
                        .body
                        .slots
                        .iter()
                        .map(|s| (s.name.clone(), s.ty.clone()))
                        .collect(),
                };
                registered_objs.insert(td.name.clone(), shape.clone());
                self.objs.insert(td.name.clone(), shape);
                for m in &td.body.members {
                    match m {
                        TopLevel::Definition(d) => {
                            let key = format!("{}::{}", td.name, d.name);
                            self.functions
                                .insert(key, FunctionDef::from_loaded_defn(d, &derived_callables));
                        }
                        TopLevel::Transaction(t) => {
                            let key = format!("{}::{}", td.name, t.name);
                            self.functions.insert(key, FunctionDef::from_txn(t));
                        }
                        _ => {}
                    }
                }
            }
        }
        // 2026-08-26 (Phase B2, plan 2026-08-26-async-phase-b2): CELLS
        // construct like objs — same shape registry (spawn's existing port
        // wiring path applies verbatim) and same `{Cell}::{member}` function
        // keys method dispatch resolves. Sealing stays compile-time
        // (typechecker cell_ports); the reference serves any declared field.
        for item in program {
            if let TopLevel::Cell(c) = item {
                let shape = ObjShape {
                    ports_in: c.ports_in.clone(),
                    ports_out: c.ports_out.clone(),
                    fields: c.fields.clone(),
                };
                registered_objs.insert(c.name.clone(), shape.clone());
                self.objs.insert(c.name.clone(), shape);
                for t in &c.transactions {
                    let key = format!("{}::{}", c.name, t.name);
                    self.functions.insert(key, FunctionDef::from_txn(t));
                }
                for d in &c.definitions {
                    let key = format!("{}::{}", c.name, d.name);
                    self.functions
                        .insert(key, FunctionDef::from_loaded_defn(d, &derived_callables));
                }
            }
        }
        self.register_trait_defaults(program, &derived_callables);
        // 2026-08-23 (enum construction): variant registry for constructors.
        // 2026-08-26 (qualified enum paths): BOTH bare and `Enum::Variant`
        // keys register; construction stores the BARE name in the Sum so
        // patterns normalize on last segment only.
        let mut registered_variants: HashMap<String, String> = HashMap::new();
        for item in program {
            if let TopLevel::TypeDef(td) = item {
                for slot in &td.body.slots {
                    if let Some(vname) = slot.name.strip_prefix("__variant_") {
                        registered_variants.insert(vname.to_string(), td.name.clone());
                        registered_variants
                            .insert(format!("{}::{}", td.name, vname), td.name.clone());
                    }
                }
            }
        }
        self.variants = registered_variants.clone();
        VARIANT_DEFS.with(|c| *c.borrow_mut() = Some(registered_variants));
        // 2026-08-23 (async A1): fresh task table per program.
        self.task_table.clear();
        self.next_task_id = 0;
        TASK_TABLE.with(|t| *t.borrow_mut() = Some(HashMap::new()));

        OBJ_SHAPES.with(|c| *c.borrow_mut() = Some(registered_objs));

        for item in program {
            if let TopLevel::Impl(i) = item {
                for d in &i.functions {
                    let key = format!("{}::{}", i.target, d.name);
                    self.functions
                        .insert(key, FunctionDef::from_loaded_defn(d, &derived_callables));
                }
            }
        }
        for item in program {
            match item {
                TopLevel::Definition(d) => {
                    self.functions.insert(
                        d.name.clone(),
                        FunctionDef::from_loaded_defn(d, &derived_callables),
                    );
                }
                TopLevel::Transaction(t) => {
                    self.functions
                        .insert(t.name.clone(), FunctionDef::from_txn(t));
                }
                _ => {}
            }
        }
        // Finalize callable dependency scopes before any initializer can call
        // into the registry. Constants and inits execute through eval_expr and
        // must see the same transitive scope as later calls.
        self.finalize_binding_dependencies();
        self.seed_constants(program);
        // 2026-08-09 (init kind, Phase 2): seed each init exactly once, before
        // any transaction runs. A seeding failure (or a duplicate init) is a
        // runtime error — the interpreter is the reference codegen must match.
        let _ = self.seed_inits(program);
    }

    /// Compute the transitive dynamic-scope dependency closure after every
    /// function/method is registered. A callee called by a function may read a
    /// caller binding; propagating those names ensures the dependency-scoped
    /// call frame exposes everything the full clone used to expose.
    fn finalize_binding_dependencies(&mut self) {
        let mut keys: Vec<String> = self.functions.keys().cloned().collect();
        keys.sort();
        let direct: Vec<DirectBindingDependencies> = keys
            .iter()
            .map(|key| {
                let def = &self.functions[key];
                collect_direct_binding_dependencies(&def.body, def.contract.as_ref())
            })
            .collect();
        let key_index: HashMap<String, usize> = keys
            .iter()
            .enumerate()
            .map(|(index, key)| (key.clone(), index))
            .collect();
        let mut method_index: HashMap<String, Vec<usize>> = HashMap::new();
        for (index, key) in keys.iter().enumerate() {
            if let Some((_, method)) = key.rsplit_once("::") {
                method_index
                    .entry(method.to_string())
                    .or_default()
                    .push(index);
            }
        }
        let mut deps: Vec<std::collections::BTreeSet<String>> = direct
            .iter()
            .map(|entry| entry.names.iter().cloned().collect())
            .collect();
        loop {
            let mut changed = false;
            for index in 0..keys.len() {
                let mut additions: Vec<String> = Vec::new();
                for call in &direct[index].calls {
                    if let Some(callee) = key_index.get(call) {
                        additions.extend(deps[*callee].iter().cloned());
                    } else if let Some(callees) = method_index.get(call) {
                        // UFCS form `method(receiver, ...)`: no bare function is
                        // registered, so propagate member-method dependencies.
                        for callee in callees {
                            additions.extend(deps[*callee].iter().cloned());
                        }
                    }
                }
                for method in &direct[index].methods {
                    if let Some(callees) = method_index.get(method) {
                        for callee in callees {
                            additions.extend(deps[*callee].iter().cloned());
                        }
                    }
                }
                for name in additions {
                    if deps[index].insert(name) {
                        changed = true;
                    }
                }
            }
            if !changed {
                break;
            }
        }
        for (index, key) in keys.iter().enumerate() {
            if let Some(def) = self.functions.get_mut(key) {
                def.binding_deps = std::sync::Arc::new(deps[index].iter().cloned().collect());
            }
        }
    }

    /// 2026-10-20 (interpreter parity trio): module constants resolve as
    /// identifiers. The backend carries them in ctx.constants; the interpreter
    /// seeds them into `state` — the same map exec_stmt passes as the binding
    /// environment — in declaration order (a constant may reference an earlier
    /// one). Split out of `load_program` (Praetor complexity).
    fn seed_constants(&mut self, program: &[TopLevel]) {
        for item in program {
            if let TopLevel::Constant(c) = item {
                if let Ok(v) =
                    eval::eval_expr(&c.expr, &mut self.heap, &mut self.state, &self.functions)
                {
                    self.state.insert(c.name.clone(), v);
                }
            }
        }
    }

    /// 2026-10-20 (interpreter parity trio): register TRAIT DEFAULTS per
    /// conforming concrete type — the interpreter's counterpart of the
    /// backend's monomorphization (`put_u16_be` -> GrowBuf). A default is
    /// registered under `{concrete}::{fn}` for every registered obj whose
    /// member set covers the trait's required (empty-body) functions; a
    /// concrete member of the same name keeps precedence. Split out of
    /// `load_program` (Praetor complexity).
    fn register_trait_defaults(&mut self, program: &[TopLevel], callables: &HashSet<String>) {
        let mut traits: Vec<(Vec<String>, Vec<(String, FunctionDef)>)> = Vec::new();
        for item in program {
            if let TopLevel::Trait(tr) = item {
                let mut required: Vec<String> = Vec::new();
                let mut defaults: Vec<(String, FunctionDef)> = Vec::new();
                for f in &tr.functions {
                    let derived = derived_body_for(f, callables);
                    if f.body.is_empty() && derived.is_none() {
                        required.push(f.name.clone());
                    } else {
                        let mut def = FunctionDef::from_defn(f);
                        if let Some(body) = derived {
                            def.body = body;
                        }
                        defaults.push((f.name.clone(), def));
                    }
                }
                if !defaults.is_empty() {
                    traits.push((required, defaults));
                }
            }
        }
        let concrete_names: Vec<String> = self.objs.keys().cloned().collect();
        for type_name in &concrete_names {
            for (required, defaults) in &traits {
                let conforms = required.iter().all(|req| {
                    self.functions
                        .contains_key(&format!("{}::{}", type_name, req))
                });
                if !conforms {
                    continue;
                }
                for (name, def) in defaults {
                    self.functions
                        .entry(format!("{}::{}", type_name, name))
                        .or_insert_with(|| def.clone());
                }
            }
        }
    }

    /// 2026-08-09 (init kind, Phase 2): evaluate each `TopLevel::Init` seeding
    /// (value expr, or body statements once) into `state` and mark the name in
    /// `init_names`. Re-seeding an already-seeded init is
    /// `RuntimeError::ImmutableInit`. Reads of the seeded value then resolve
    /// through the normal identifier path.
    pub fn seed_inits(&mut self, program: &[TopLevel]) -> Result<(), RuntimeError> {
        for item in program {
            if let TopLevel::Init(init) = item {
                self.seed_init(init)?;
            }
        }
        Ok(())
    }

    /// Seed one `TopLevel::Init` — value form evaluates its expr; body form
    /// runs its statements once (a `term <expr>` yields the value; a bare
    /// `term;` is a convergence checkpoint leaving Void). Re-seeding a seeded
    /// init is `RuntimeError::ImmutableInit`.
    fn seed_init(&mut self, init: &crate::ast::top::InitDecl) -> Result<(), RuntimeError> {
        if self.init_names.contains(&init.name) || self.state.contains_key(&init.name) {
            return Err(RuntimeError::ImmutableInit(init.name.clone()));
        }
        if let Some(value) = &init.value {
            let v = self.eval_expr(value)?;
            self.state.insert(init.name.clone(), v);
        } else {
            let seeded = self.seed_body(&init.body)?;
            self.state.insert(init.name.clone(), seeded);
        }
        self.init_names.insert(init.name.clone());
        Ok(())
    }

    /// Run a body-form init's statements once and return the seeded value.
    fn seed_body(&mut self, body: &[Statement]) -> Result<Value, RuntimeError> {
        let mut seeded = Value::Void;
        for stmt in body {
            match self.exec_stmt(stmt) {
                Ok(v) => seeded = v,
                Err(RuntimeError::TermReturn(v)) => return Ok(v),
                Err(e) => return Err(e),
            }
        }
        Ok(seeded)
    }

    /// 2026-07-28: Phase B.1 — Look up a function definition by name.
    pub fn lookup_function(&self, name: &str) -> Option<&FunctionDef> {
        self.functions.get(name)
    }

    /// 2026-10-05 (callable-txn convergence): run a callable's body ONCE,
    /// returning the `term` value (or `None` on fall-through). Extracted so
    /// the convergence loop in `call_function` stays loop-depth 1.
    fn run_body_once(&mut self, body: &[Statement]) -> Result<Option<Value>, RuntimeError> {
        // 2026-10-06 (BUGS.md "json.bv array parsing hangs in the interpreter"):
        // a body's value is its TRAILING EXPRESSION when no `term` fires — the
        // backend returns `json_parse`'s tail `match` (which has no `term`), so
        // the reference must too. The old loop dropped every `Ok(v)`, so any
        // defn without an explicit `term` returned the initial `Int(0)` (Rule 5).
        let mut last: Option<Value> = None;
        for stmt in body {
            match self.exec_stmt(stmt) {
                Ok(v) => last = Some(v),
                Err(RuntimeError::TermReturn(v)) => return Ok(Some(v)),
                Err(e) => return Err(e),
            }
        }
        Ok(last)
    }

    /// 2026-07-28: Phase B.1 — Call a function by name with pre-evaluated
    /// argument values. Binds parameters, executes body, returns result.
    /// Saves and restores any state keys that overlap with parameter names.
    pub fn call_function(&mut self, name: &str, args: &[Value]) -> Result<Value, RuntimeError> {
        charge_fuel()?;
        let _call_depth = enter_call()?;
        let defn = self
            .lookup_function(name)
            .cloned()
            .ok_or_else(|| RuntimeError::UndefinedFunction(name.to_string()))?;

        if defn.parameters.len() != args.len() {
            return Err(RuntimeError::TypeError {
                expected: format!("{} arguments", defn.parameters.len()),
                found: format!("{} arguments", args.len()),
            });
        }

        // Save any existing state keys that overlap with parameter names
        let mut saved: HashMap<String, Option<Value>> = HashMap::new();
        for param in &defn.parameters {
            saved.insert(param.clone(), self.state.get(param).cloned());
        }

        // Bind parameters
        for (i, name) in defn.parameters.iter().enumerate() {
            self.state.insert(name.clone(), args[i].clone());
        }

        // 2026-10-05 (callable-txn convergence): a `txn` LOOPS until its
        // postcondition holds (BUGS.md "callable txn" 2392/2423); the pre
        // gates each entry. 2026-10-16 (term-semantics plan §1): `kind`
        // decides — a defn is LINEAR (runs once; its P-gated bare terms
        // were lowered into the body at registration, so the post lives at
        // the term sites, not in this loop). Mirrors the backend (Rule 5).
        // 2026-07-28: Term with value signals early return via TermReturn.
        // 2026-08-09 (Phase 10): use exec_stmt so `defer` registers cleanup.
        let mut result = Value::Atom(Atom::Int(0));
        if defn.kind == FnKind::Defn {
            if let Some(v) = self.run_body_once(&defn.body)? {
                result = v;
            }
            // 2026-08-09 (Phase 10): deferred cleanup runs on exit — normal
            // fall-through AND term (the firing completed either way).
            let _ = self.flush_defers();
        } else {
            loop {
                if let Some(c) = &defn.contract {
                    if !matches!(c.pre_condition, Expr::Bool(true)) {
                        let pv = self.eval_expr(&c.pre_condition)?;
                        if !pv.is_true() {
                            break;
                        }
                    }
                }
                if let Some(v) = self.run_body_once(&defn.body)? {
                    result = v;
                }
                // 2026-08-09 (Phase 10): deferred cleanup runs on EVERY exit —
                // normal fall-through AND term (the firing completed either way).
                let _ = self.flush_defers();
                match &defn.contract {
                    Some(c) if !matches!(c.post_condition, Expr::Bool(true)) => {
                        let qv = self.eval_expr(&c.post_condition)?;
                        if qv.is_true() {
                            break;
                        }
                    }
                    _ => break,
                }
            }
        }

        // Restore saved state
        for (name, saved_val) in saved {
            match saved_val {
                Some(val) => {
                    self.state.insert(name, val);
                }
                None => {
                    self.state.remove(&name);
                }
            }
        }

        Ok(result)
    }

    pub fn eval_expr(&mut self, expr: &Expr) -> Result<Value, RuntimeError> {
        eval_expr(expr, &mut self.heap, &mut self.state, &self.functions)
    }

    pub fn exec_stmt(&mut self, stmt: &Statement) -> Result<Value, RuntimeError> {
        charge_fuel()?;
        // 2026-08-09 (init kind, Phase 2): an `init` is seeded once and
        // immutable — a write to one at runtime is a reference violation
        // (the typechecker rejects it statically; this is the defensive
        // runtime half, matching the backend's seeded-global store).
        if let Some(name) = statement_write_target(stmt) {
            if self.init_names.contains(name) {
                return Err(RuntimeError::ImmutableInit(name.to_string()));
            }
        }
        // 2026-08-09 (Phase 10): `defer { ... }` registers cleanup — push the
        // body onto the defer stack (flushed LIFO on term/rollback/endprogram).
        if let Statement::Defer(body) = stmt {
            self.defer_stack.push(body.clone());
            return Ok(Value::Void);
        }
        eval_statement(stmt, &mut self.heap, &mut self.state, &self.functions)
    }

    /// 2026-08-09 (Phase 10): run all registered `defer` cleanups LIFO. Called
    /// on term/rollback/endprogram; the stack is drained (each defer runs once).
    pub fn flush_defers(&mut self) -> Result<(), RuntimeError> {
        while let Some(body) = self.defer_stack.pop() {
            for stmt in &body {
                self.exec_stmt(stmt)?;
            }
        }
        Ok(())
    }

    /// Pattern match a value against a pattern. Delegates to the full
    /// implementation in eval.rs (used by eval_match and kept here for
    /// API compatibility).
    pub fn pattern_match(
        pat: &crate::ast::Pattern,
        val: &Value,
        bindings: &mut HashMap<String, Value>,
    ) -> bool {
        crate::interpreter::pattern_match(pat, val, bindings)
    }

    /// Compute the nesting depth of a product value (for FFI marshalling).
    pub fn list_nesting_depth(val: &Value) -> usize {
        match val {
            Value::Product { fields, .. } => {
                fields
                    .iter()
                    .map(|v| Self::list_nesting_depth(v))
                    .max()
                    .unwrap_or(0)
                    + 1
            }
            _ => 0,
        }
    }

    /// Expand coordinate dimensions into a flat list of indices (for FFI).
    pub fn expand_coordinates(coords: &[Expr], dims: usize) -> Result<Vec<Value>, RuntimeError> {
        let mut result = Vec::new();
        for coord in coords {
            match coord {
                Expr::Decimal(n) => result.push(Value::int(*n)),
                _ => {
                    return Err(RuntimeError::TypeError {
                        expected: "integer".to_string(),
                        found: format!("{:?}", coord),
                    });
                }
            }
        }
        Ok(result)
    }
}

impl Default for Interpreter {
    fn default() -> Self {
        Self::new()
    }
}

/// 2026-08-09 (init kind, Phase 2): the top-level name a statement writes, if
/// it is a plain identifier assignment/arrow write. Used by exec_stmt to
/// reject writes to seeded `init` names (the typechecker rejects them
/// statically; this is the defensive runtime half).
fn statement_write_target<'a>(stmt: &'a Statement) -> Option<&'a str> {
    match stmt {
        Statement::Assign(lhs, _) => match lhs {
            Expr::Identifier(name) => Some(name.as_str()),
            _ => None,
        },
        Statement::ArrowAssign { target, .. } => match target.as_ref() {
            Some(t) => match t.as_ref() {
                Expr::Identifier(name) => Some(name.as_str()),
                _ => None,
            },
            None => None,
        },
        _ => None,
    }
}

/// Signature for foreign function implementations registered in the FFI registry.
pub type ForeignFn = fn(Vec<Value>) -> Result<Value, RuntimeError>;

/// A primitive atom value. Grouped under `Value::Atom` (SPEC §2.2 "optimized
/// primitive atoms") so the eval path can dispatch on one category while the
/// atom kind stays first-class — `as_i64`/`as_f64`/`as_bool` promote every
/// atom C-style (Bool→0|1, Char→code point), matching the backend's
/// protocol-category dispatch.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Atom {
    Int(i64),
    Float(f64),
    /// 2026-11-19 (issue #137): a value whose DECLARED storage width is
    /// binary32. The f64 field holds the exactly-narrowed value; the
    /// variant is what the raw-word door reads to emit the binary32 bit
    /// pattern instead of the binary64 one. Produced at the static width
    /// positions (let annotation, parameter binding, cast target, return
    /// type); arithmetic keeps Float32×Float32 in f32 and promotes to f64
    /// on any wider operand, mirroring the backend's declared-type
    /// lowering.
    Float32(f32),
    /// 2026-12-23: a value whose declared storage width is binary16. The f32
    /// field holds the exactly half-rounded value (a binary16 value is always
    /// representable in f32), so arithmetic can promote it exactly and code
    /// generated at `half` gets the same value domain.
    Float16(f32),
    Bool(bool),
    Char(char),
}

/// The representational value in the Briev interpreter.
///
/// 2026-08-06 (Phase 17, Slice A): `Enum`, `Instance`, `HashMap`, and `Defn`
/// were dropped — they had no live producers/consumers (only orphaned
/// `features/*` and `PropertyValue` false positives). `Int`/`Float`/`Bool`/
/// `Char` now live under `Atom`. `List` survives only for reactor state
/// collections and is slated for replacement by a product in a later slice;
/// `Constructor` is the derive (CEGIS) engine's synthesis shape.
///
/// 2026-08-06 (Slice B): `Product` added as the product value (tuples, list
/// literals, struct fields in declared order). SPEC §2.2 — stdlib list/map
/// behavior is NOT interpreter knowledge; the interpreter holds the field
/// sequence, stdlib owns the semantics.
///
/// 2026-08-22 (Phase 7b): the one-slot event storage behind an
/// `EventQ` value (SPEC §9.5 `.Ready` + payload semantics).
#[derive(Debug, Clone)]
pub struct EventSlot {
    pub ready: bool,
    pub payload: Option<Value>,
    /// 2026-08-26 (async Phase B): task ids blocked reading this slot's
    /// payload while unready. Drained (and each waiter re-marked `Ready`)
    /// when a producer fires the port — SPEC §9.5/§12.2 wake semantics.
    /// TEMP undo: drop the field + `fire_slot_wake` to return to Phase A
    /// strict-error reads.
    pub waiters: Vec<u64>,
}

/// Binding and argument copies share byte storage and keep the same identity
/// when a program asks for the native String address.
#[derive(Clone)]
pub struct InlineBytes {
    bytes: std::rc::Rc<[u8]>,
    origin: ByteOrigin,
}

#[derive(Clone, Copy)]
enum ByteOrigin {
    Literal,
    Host(u64),
}

impl std::ops::Deref for InlineBytes {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        &self.bytes
    }
}

impl std::fmt::Debug for InlineBytes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.bytes.fmt(f)
    }
}

impl PartialEq for InlineBytes {
    fn eq(&self, other: &Self) -> bool {
        self.bytes == other.bytes
    }
}

impl InlineBytes {
    fn new(bytes: Vec<u8>, origin: ByteOrigin) -> Self {
        Self {
            bytes: bytes.into(),
            origin,
        }
    }
}

/// 2026-08-06 (Slice D): struct literals produce a product carrying its
/// declared field names (`names: Some(...)`); field access resolves the
/// index from that map. Tuples and list literals stay unnamed (`names: None`).
#[derive(Debug, Clone)]
pub enum Value {
    /// Variable-width byte storage for inline strings and opaque program data.
    Bits(InlineBytes),

    /// 2026-11-19: raw Data word, distinct from its numeric interpretation.
    /// Carry the category through bindings, calls and aggregates so Data→String
    /// reads the represented buffer instead of formatting its address as Int.
    /// Retire this dynamic tag when interpreter operands retain static types.
    Data(u64),

    /// 2026-07-14: Typed value variants for generic op dispatch.
    /// These allow the interpreter to distinguish int from float values
    /// when both would be valid as raw Bits(Vec<u8>).
    Atom(Atom),

    /// A product: field sequence in declared order. `names` is present for
    /// struct literals (drives `Expr::Field`), absent for tuples/list
    /// literals (positional only). The interpreter is dynamically typed, so
    /// the name→index map is carried with the value rather than resolved from
    /// type context (which eval has none of).
    Product {
        /// Shared immutable field storage; mutations copy on write so both
        /// interpreter value semantics and cheap dynamic-scope binding copies hold.
        fields: Rc<Vec<Value>>,
        names: Option<std::sync::Arc<Vec<String>>>,
    },

    /// 2026-08-22 (Phase 5b): a trait object — `let g: dyn Greeter = d`.
    /// Carries the trait AND the concrete type name so member calls can find
    /// the impl body (`Concrete::fn`) and thread the receiver when the
    /// trait function's first parameter is `Self`.
    Dyn {
        trait_name: String,
        concrete: String,
        inner: Box<Value>,
    },

    /// 2026-08-22 (Phase 7b, SPEC §9.5): an EVENT PORT slot — one event
    /// deep. Shared behind Rc<RefCell> so a producer instance and every
    /// consumer wiring see the SAME storage: `.Ready` reads the flag,
    /// payload projection reads the current event, firing replaces both.
    EventQ(std::rc::Rc<std::cell::RefCell<EventSlot>>),

    /// 2026-08-22 (Phase 7b, SPEC §9.5): an object INSTANCE — named fields
    /// (slots AND ports) behind shared storage so member calls mutate the
    /// same identity the caller holds.
    Instance {
        type_name: String,
        fields: std::rc::Rc<std::cell::RefCell<HashMap<String, Value>>>,
    },

    Void,
    Ref(Box<Value>),

    /// 2026-12-18 (#274): a binding whose storage has been address-taken.
    /// Normal identifier reads unwrap the cell (value semantics); `&name`
    /// clones the Rc so callee pointer/slice parameters mutate the same
    /// storage the caller observes.
    Alias(Rc<RefCell<Value>>),

    /// 2026-12-23: a bare float local (`let d: Double;`) whose first
    /// assignment has not happened yet.  The slot was declared with static
    /// width W, so the first assignment must encode its RHS at W (the same
    /// conversion the backend performs at the declaration slot).  Ordinary
    /// identifier reads reject this placeholder rather than exposing a zero.
    /// Undo: drop the variant once interpreter operands retain static types.
    UninitializedFloat(u32),

    /// 2026-12-18 (#274): a live typed pointer/slice. `cell` is the backing
    /// binding storage and `indices` is the exact path to the pointee (empty
    /// for a whole value or slice container). `len` is present for a slice
    /// view. Unlike the legacy dead `Ref(Box<Value>)` (kept for old
    /// interpreter unit shapes), this carries identity and is writable through
    /// pointer/slice indexing and field/nested-element paths.
    Pointer {
        cell: Rc<RefCell<Value>>,
        indices: Vec<usize>,
        len: Option<usize>,
        readonly: bool,
    },

    /// 2026-08-06 (Slice E): a closure — lambda params, body, and the captured
    /// environment snapshot at creation. Application (Expr::Call on a closure
    /// binding) binds params into a fresh env seeded from the captured one;
    /// mutations never leak to the captured env or the caller (re-entrant).
    Closure {
        params: Arc<Vec<String>>,
        body: Arc<Expr>,
        env: Arc<HashMap<String, Value>>,
    },

    // ── Compound types (synthesis engine) ────────────────────────────
    /// 2026-08-06 (Slice H): a sum — an enum variant with payload, produced by
    /// the derive (CEGIS) engine's `evaluate_synthesized` for `Call`/variant
    /// expressions. The variant NAME travels with the value (SPEC §2.2
    /// "sums"): the interpreter has no separate type registry, so name-based
    /// pattern matching (Pattern::EnumVariant) and `Type` reflection resolve
    /// from the value itself. The plan sketched a tag-index + global table;
    /// carrying the name avoids global mutable tag state and keeps derive's
    /// name-based variant dispatch working unchanged. Undo: if a shared type
    /// registry ever reaches the interpreter, replace the name with a tag.
    /// Renamed from `Constructor` (the synthesis-tree name was misleading —
    /// the value is a tagged compound, not a constructor expression).
    Sum {
        name: String,
        payload: Rc<Vec<Value>>,
    },

    /// 2026-08-07 (Phase 7): an iterable range — `start..end` (half-open) or
    /// `start..=end` (inclusive). Produced by `Expr::Range`; consumed by
    /// `foreach` (SPEC §11.4 counted iteration).
    Range {
        start: i64,
        end: i64,
        inclusive: bool,
    },
}

/// 2026-08-22 (Phase 7b): manual equality — shared-storage variants
/// (EventQ, Instance) compare by IDENTITY (same underlying slot), the way
/// wiring semantics demand; everything else compares structurally.
impl PartialEq for Value {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Value::EventQ(a), Value::EventQ(b)) => std::rc::Rc::ptr_eq(a, b),
            (
                Value::Instance {
                    type_name: ta,
                    fields: fa,
                },
                Value::Instance {
                    type_name: tb,
                    fields: fb,
                },
            ) => ta == tb && std::rc::Rc::ptr_eq(fa, fb),
            _ => match std::mem::discriminant(self) == std::mem::discriminant(other) {
                true => self.debug_eq(other),
                false => false,
            },
        }
    }
}

thread_local! {
    /// 2026-08-23 (enum construction): active variant registry mirror.
    static VARIANT_DEFS: std::cell::RefCell<Option<HashMap<String, String>>> =
        const { std::cell::RefCell::new(None) };
    /// 2026-08-23 (async scheduler A1): active task table mirror.
    static TASK_TABLE: std::cell::RefCell<Option<HashMap<u64, TaskEntry>>> =
        const { std::cell::RefCell::new(None) };
    /// 2026-08-22 (Phase 7b): process-local mirror of the ACTIVE
    /// interpreter's obj shapes, read by the spawn constructor deep inside
    /// expression evaluation where no scope carries them. The interpreter
    /// is single-threaded and one program is active per thread — the last
    /// `load_program` wins.
    static OBJ_SHAPES: std::cell::RefCell<Option<HashMap<String, ObjShape>>> =
        const { std::cell::RefCell::new(None) };
    /// 2026-08-26 (async Phase B): the task id whose segment is executing,
    /// or `u64::MAX` outside any task. Read deep inside Field-on-EventQ to
    /// decide block-in-task vs strict-error-at-top-level. Same thread-local
    /// justification as TASK_TABLE/OBJ_SHAPES.
    static CURRENT_TASK: std::cell::Cell<u64> = const { std::cell::Cell::new(u64::MAX) };
}

/// 2026-08-26 (async Phase B): mark which task's segment is running.
/// `None` restores top-level context (strict unready-read errors).
pub fn set_current_task(id: Option<u64>) {
    CURRENT_TASK.with(|c| c.set(id.unwrap_or(u64::MAX)));
}

/// 2026-08-26 (async Phase B): the running task, if any.
pub fn current_task_id() -> Option<u64> {
    let id = CURRENT_TASK.with(|c| c.get());
    if id == u64::MAX { None } else { Some(id) }
}

/// Active variant registry for constructor calls (Phase 7b/enum plan).
pub fn variant_defs() -> Option<HashMap<String, String>> {
    VARIANT_DEFS.with(|c| c.borrow().clone())
}

/// 2026-08-23 (async Phase A2): register a PENDING task — spawned but not
/// yet executed. The first `await` triggers `execute_and_consume`.
/// 2026-08-26 (Phase B): `param_names` drives the port-read pre-split —
pub fn register_pending_task(
    id: u64,
    fn_name: String,
    args: Vec<Value>,
    body: Vec<Statement>,
    param_names: &[String],
) {
    // 2026-08-26 (Phase C): the splitter is SHARED with the LLVM backend's
    // frontend pass (analysis::task_segments) - one segmentation, both
    // consumers, parity by construction. Split rules live there.
    let segments = crate::analysis::task_segments::split_task_body(&body, param_names);
    TASK_TABLE.with(|t| {
        if let Some(table) = t.borrow_mut().as_mut() {
            table.insert(
                id,
                TaskEntry {
                    id,
                    fn_name,
                    status: TaskStatus::Ready,
                    result: None,
                    pending_args: Some(args),
                    segments,
                    current_segment: 0,
                },
            );
        }
    });
}

/// 2026-08-23 (async Phase A2): look up a pending task and return its
/// captured args for execution. Marks the task as Done with the result.
pub fn take_pending_task(id: u64) -> Option<(String, Vec<Value>)> {
    // 2026-08-23 (Phase A3): do NOT change status here — execute_pending_task
    // needs the segments via take_task_segments, which requires Ready/Yielded.
    // Status transitions to Done only after ALL segments complete (mark_done).
    TASK_TABLE.with(|t| {
        let mut table_ref = t.borrow_mut();
        let table = table_ref.as_mut()?;
        let entry = table.get_mut(&id)?;
        if entry.status == TaskStatus::Ready || entry.status == TaskStatus::Yielded {
            if let Some(args) = entry.pending_args.take() {
                return Some((entry.fn_name.clone(), args));
            }
        }
        None
    })
}

/// 2026-08-23 (async Phase A2): store the result after lazy execution.
pub fn complete_task(id: u64, result: Value) {
    TASK_TABLE.with(|t| {
        let mut table_ref = t.borrow_mut();
        if let Some(table) = table_ref.as_mut() {
            if let Some(entry) = table.get_mut(&id) {
                entry.result = Some(result);
            }
        }
    });
}

/// Snapshot of the active obj shapes for spawn construction (Phase 7b).
pub fn obj_shapes() -> Option<HashMap<String, ObjShape>> {
    OBJ_SHAPES.with(|c| c.borrow().clone())
}

impl Value {
    /// Structural fallback used by PartialEq for same-variant pairs without
    /// shared storage. Kept coarse: exact structural equality for the
    /// data-bearing shapes the reactor compares in practice.
    fn debug_eq(&self, other: &Self) -> bool {
        use Value::*;
        match (self, other) {
            (Bits(a), Bits(b)) => a == b,
            (Data(a), Data(b)) => a == b,
            (Atom(a), Atom(b)) => a == b,
            (
                Product {
                    fields: fa,
                    names: na,
                },
                Product {
                    fields: fb,
                    names: nb,
                },
            ) => fa == fb && na == nb,
            (Void, Void) => true,
            (Ref(a), Ref(b)) => a == b,
            (UninitializedFloat(a), UninitializedFloat(b)) => a == b,
            (Alias(a), Alias(b)) => Rc::ptr_eq(a, b),
            (
                Pointer {
                    cell: ca,
                    indices: ia,
                    len: la,
                    readonly: ra,
                },
                Pointer {
                    cell: cb,
                    indices: ib,
                    len: lb,
                    readonly: rb,
                },
            ) => Rc::ptr_eq(ca, cb) && ia == ib && la == lb && ra == rb,
            (
                Sum {
                    name: na,
                    payload: pa,
                },
                Sum {
                    name: nb,
                    payload: pb,
                },
            ) => na == nb && pa == pb,
            (
                Range {
                    start: sa,
                    end: ea,
                    inclusive: ia,
                },
                Range {
                    start: sb,
                    end: eb,
                    inclusive: ib,
                },
            ) => sa == sb && ea == eb && ia == ib,
            (
                Dyn {
                    trait_name: ta,
                    concrete: ca,
                    inner: ia,
                },
                Dyn {
                    trait_name: tb,
                    concrete: cb,
                    inner: ib,
                },
            ) => ta == tb && ca == cb && ia == ib,
            _ => format!("{:?}", self) == format!("{:?}", other),
        }
    }
}

// 2026-08-06 (Slice I): the last ad-hoc variant (`List`) is dropped — no
// producer remained (eval yields Product; FFI marshals through
// ffi::marshal_value). The semantic model is now atoms, bits, products,
// sums, references, closures, void (SPEC §2.2).
//
// 2026-07-14: Re-added List/Enum/Instance/HashMap variants for FFI bridge
// code that marshals structured types between native libraries and the
// interpreter. These are FFI-only — no interpreter eval path produces
// them. (All dropped by 2026-08-06 Slice A/I; FFI marshalling lives in
// ffi.rs.)

impl Value {
    pub fn int(n: i64) -> Self {
        Value::Atom(Atom::Int(n))
    }

    pub fn float(f: f64) -> Self {
        Value::Atom(Atom::Float(f))
    }

    /// A binary32-stored float (issue #137).
    pub fn float32(f: f32) -> Self {
        Value::Atom(Atom::Float32(f))
    }

    /// A binary16 value: `f` is rounded to IEEE-754 binary16 first, then
    /// stored exactly in the f32 field.
    pub fn float16(f: f32) -> Self {
        Value::Atom(Atom::Float16(f16_bits_to_f32(f32_to_f16_bits(f))))
    }

    /// Build a float value at a declared storage width (bits).
    pub fn float_at_width(f: f64, bits: u64) -> Self {
        match bits {
            0..=16 => Value::Atom(Atom::Float16(round_f64_to_f16(f))),
            17..=32 => Value::Atom(Atom::Float32(f as f32)),
            _ => Value::Atom(Atom::Float(f)),
        }
    }

    /// Declared/dynamic float storage width in bits, if this is a float.
    pub fn float_width_bits(&self) -> Option<u32> {
        match self {
            Value::Alias(cell) => cell.borrow().float_width_bits(),
            Value::Atom(Atom::Float16(_)) => Some(16),
            Value::Atom(Atom::Float32(_)) => Some(32),
            Value::Atom(Atom::Float(_)) => Some(64),
            _ => None,
        }
    }

    pub fn bool(b: bool) -> Self {
        Value::Atom(Atom::Bool(b))
    }

    pub fn char(c: char) -> Self {
        Value::Atom(Atom::Char(c))
    }

    pub fn bits(data: Vec<u8>) -> Self {
        // Values are thread-local, as is the interpreter. Clones carry the
        // same identity even when evaluated in separate heap snapshots.
        thread_local! { static NEXT_BYTES: std::cell::Cell<u64> = const { std::cell::Cell::new(0) }; }
        let identity = NEXT_BYTES.with(|next| {
            let id = next.get();
            next.set(id + 1);
            id
        });
        Value::Bits(InlineBytes::new(data, ByteOrigin::Host(identity)))
    }

    pub fn product(fields: Vec<Value>) -> Self {
        Value::Product {
            fields: Rc::new(fields),
            names: None,
        }
    }

    pub fn named_product(fields: Vec<Value>, names: Vec<String>) -> Self {
        Value::Product {
            fields: Rc::new(fields),
            names: Some(std::sync::Arc::new(names)),
        }
    }

    pub fn sum(name: String, payload: Vec<Value>) -> Self {
        Value::Sum {
            name,
            payload: Rc::new(payload),
        }
    }

    pub fn void() -> Self {
        Value::Void
    }

    /// Extract first 8 bytes as little-endian i64.
    // 2026-07-14: Zero-pad buffers shorter than 8 bytes so small bit
    // values (zero_bits(4), zext of 1-byte bool) convert correctly.
    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Value::Alias(cell) => cell.borrow().as_i64(),
            Value::Data(bits) => Some(*bits as i64),
            Value::Atom(Atom::Int(n)) => Some(*n),
            Value::Atom(Atom::Bool(b)) => Some(if *b { 1 } else { 0 }),
            Value::Atom(Atom::Char(c)) => Some(*c as i64),
            Value::Bits(bytes) => {
                let mut arr = [0u8; 8];
                let copy_len = bytes.len().min(8);
                arr[..copy_len].copy_from_slice(&bytes[..copy_len]);
                Some(i64::from_le_bytes(arr))
            }
            _ => None,
        }
    }

    /// Extract first 8 bytes as f64.
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Value::Alias(cell) => cell.borrow().as_f64(),
            Value::Data(bits) => Some(f64::from_bits(*bits)),
            Value::Atom(Atom::Float(f)) => Some(*f),
            Value::Atom(Atom::Float32(f)) => Some(*f as f64),
            Value::Atom(Atom::Float16(f)) => Some(*f as f64),
            Value::Atom(Atom::Bool(b)) => Some(if *b { 1.0 } else { 0.0 }),
            Value::Atom(Atom::Char(c)) => Some(*c as i64 as f64),
            Value::Bits(bytes) if bytes.len() >= 8 => {
                let arr: [u8; 8] = bytes[..8].try_into().ok()?;
                Some(f64::from_le_bytes(arr))
            }
            _ => None,
        }
    }

    /// True for a Float-typed atom (drives numeric-domain selection: a Float
    /// operand promotes an integer/comparison to f64). Both storage widths
    /// count — Float32 is a Float with narrower storage, not a different
    /// protocol.
    pub fn is_float(&self) -> bool {
        match self {
            Value::Alias(cell) => cell.borrow().is_float(),
            _ => matches!(
                self,
                Value::Atom(Atom::Float(_))
                    | Value::Atom(Atom::Float32(_))
                    | Value::Atom(Atom::Float16(_))
            ),
        }
    }

    /// Numeric value in the f64 domain: Floats exactly, integers/bools/chars
    /// widened. Used to compare/combine a Float with an integer operand.
    pub fn as_number_f64(&self) -> Option<f64> {
        match self {
            Value::Alias(cell) => cell.borrow().as_number_f64(),
            Value::Atom(Atom::Float(f)) => Some(*f),
            Value::Atom(Atom::Float32(f)) => Some(*f as f64),
            Value::Atom(Atom::Float16(f)) => Some(*f as f64),
            Value::Atom(Atom::Int(n)) => Some(*n as f64),
            Value::Atom(Atom::Bool(b)) => Some(if *b { 1.0 } else { 0.0 }),
            Value::Atom(Atom::Char(c)) => Some(*c as i64 as f64),
            Value::Bits(bytes) if bytes.len() >= 8 => {
                let arr: [u8; 8] = bytes[..8].try_into().ok()?;
                Some(f64::from_le_bytes(arr))
            }
            _ => None,
        }
    }

    /// Extract first byte as bool.
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Value::Alias(cell) => cell.borrow().as_bool(),
            Value::Atom(Atom::Bool(b)) => Some(*b),
            Value::Atom(Atom::Char(c)) => Some(*c != '\0'),
            Value::Bits(bytes) => bytes.first().map(|b| *b != 0),
            _ => None,
        }
    }

    /// Check if the value is truthy (any non-zero byte).
    pub fn is_true(&self) -> bool {
        self.as_bool().unwrap_or(false)
    }

    /// Dereference this value as a Briev String's content bytes.
    ///
    /// 2026-08-01 (B1): A Briev String is either raw bytes (`Value::Bits`,
    /// produced by literals and the get_env! macro) or a heap handle
    /// (`Value::Atom(Atom::Int(addr))` pointing at `[len: i64][payload]`,
    /// produced by FFI marshalling like EnvGet#). This is the single deref
    /// used by content equality (Eq/Ne) and any op that needs the string
    /// payload. Returns `None` when the value is not a String (so numeric
    /// comparisons fall through to their own paths). Undo: if the heap-handle
    /// encoding is ever removed, drop the `Atom::Int` arm and keep the Bits arm.
    pub fn string_bytes(&self, heap: &VirtualHeap) -> Option<Vec<u8>> {
        match self {
            Value::Alias(cell) => cell.borrow().string_bytes(heap),
            Value::Bits(bytes) => match heap.byte_address(bytes) {
                Some(address) => heap.string_payload(address).map(<[u8]>::to_vec),
                None => Some(bytes.to_vec()),
            },
            Value::Atom(Atom::Int(addr)) if *addr > 0 => {
                // 2026-08-01 (B1): i64_to_bits(n) produces an Int atom, so an
                // Int atom is ambiguous between a real int and a heap string
                // handle. Only deref as a heap string when the address is an
                // actual heap allocation with a readable [len: i64] header —
                // otherwise return None so numeric comparisons fall through.
                let len = heap.read(*addr as u64, 8)?.to_vec();
                let len = i64::from_le_bytes(len.try_into().unwrap_or([0u8; 8]));
                if len > 0 {
                    heap.read(*addr as u64 + 8, len as usize)
                        .map(|p| p.to_vec())
                } else {
                    Some(Vec::new())
                }
            }
            _ => None,
        }
    }
}

/// Convert i64 to an Int atom value.
pub fn i64_to_bits(n: i64) -> Value {
    Value::int(n)
}

/// Convert f64 to a Float atom value.
pub fn f64_to_bits(f: f64) -> Value {
    Value::float(f)
}

/// Convert bool to a Bool atom value.
pub fn bool_to_bits(b: bool) -> Value {
    Value::bool(b)
}

/// Create a zero-filled Bits value of the given byte size.
pub fn zero_bits(size: usize) -> Value {
    Value::bits(vec![0u8; size])
}

/// IEEE-754 binary16 ↔ binary32 conversion helpers for the reference
/// interpreter. Binary16 values are stored exactly in f32; the direct f64
/// conversion avoids an intermediate rounding when a decimal literal or
/// arithmetic result lands in a Half slot.
pub(crate) fn f16_bits_to_f32(bits: u16) -> f32 {
    let sign = ((bits & 0x8000) as u32) << 16;
    let exp = ((bits >> 10) & 0x1f) as u32;
    let mant = (bits & 0x03ff) as u32;
    if exp == 0 {
        if mant == 0 {
            return f32::from_bits(sign);
        }
        let value = (mant as f32) * 2f32.powi(-24);
        return if sign != 0 { -value } else { value };
    }
    if exp == 31 {
        return f32::from_bits(sign | 0x7f80_0000 | (mant << 13));
    }
    f32::from_bits(sign | ((exp + 112) << 23) | (mant << 13))
}

pub(crate) fn f64_to_f16_bits(value: f64) -> u16 {
    let bits = value.to_bits();
    let sign = ((bits >> 48) & 0x8000) as u16;
    let exp = ((bits >> 52) & 0x7ff) as i32;
    let mant = bits & 0x000f_ffff_ffff_ffff;
    if exp == 0x7ff {
        if mant == 0 {
            return sign | 0x7c00;
        }
        let payload = ((mant >> 42) as u16).max(1);
        return sign | 0x7c00 | payload;
    }
    let unbiased = exp - 1023;
    if unbiased > 15 {
        return sign | 0x7c00;
    }
    if unbiased >= -14 {
        let h_exp = (unbiased + 15) as u16;
        let mut h_mant = (mant >> 42) as u16;
        let remainder = mant & ((1u64 << 42) - 1);
        let halfway = 1u64 << 41;
        if remainder > halfway || (remainder == halfway && (h_mant & 1) != 0) {
            h_mant += 1;
            if h_mant == 0x400 {
                h_mant = 0;
                let next_exp = h_exp + 1;
                if next_exp >= 0x1f {
                    return sign | 0x7c00;
                }
                return sign | (next_exp << 10);
            }
        }
        return sign | (h_exp << 10) | h_mant;
    }
    if unbiased < -24 {
        return sign;
    }
    let full = (1u64 << 52) | mant;
    let shift = (28 - unbiased) as u32;
    let mut m = (full >> shift) as u16;
    let remainder = full & ((1u64 << shift) - 1);
    let halfway = 1u64 << (shift - 1);
    if remainder > halfway || (remainder == halfway && (m & 1) != 0) {
        m += 1;
    }
    if m >= 0x400 {
        return sign | (1 << 10);
    }
    sign | m
}

pub(crate) fn round_f64_to_f16(value: f64) -> f32 {
    f16_bits_to_f32(f64_to_f16_bits(value))
}

pub(crate) fn f32_to_f16_bits(value: f32) -> u16 {
    f64_to_f16_bits(value as f64)
}

/// 2026-07-28: Phase B.0 — Compare two values within relative tolerance.
/// Used by derivation assertion verification for FP relaxed equivalence.
/// For Float values, checks relative error: |a - e| / max(|e|, 1e-10) <= tol.
/// Non-float values must match exactly.
pub fn values_within_tolerance(actual: &Value, expected: &Value, tol: f64) -> bool {
    match (actual.as_f64(), expected.as_f64()) {
        (Some(a), Some(e)) if actual.is_float() && expected.is_float() => {
            let diff = (a - e).abs();
            let mag = e.abs().max(1e-10);
            diff / mag <= tol
        }
        _ => actual == expected,
    }
}

/// 2026-12-26 (blood-adoption P4): one draw a seeded test block made from
/// the tape — the kind of call and the value it produced. Recorded live,
/// shrunk on failure, and carried in the replay token so `brievc test
/// --replay TOKEN` reproduces the exact failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TapeDrawKind {
    /// `tape.pick#(n)` — a value in `0..n`.
    Pick { n: i64 },
    /// `tape.span#(lo, hi)` — a value in `lo..=hi`.
    Span { lo: i64, hi: i64 },
}

/// 2026-12-26 (blood-adoption P4): one recorded tape draw.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TapeDraw {
    pub kind: TapeDrawKind,
    pub value: i64,
}

/// 2026-12-26 (blood-adoption P4): the seeded test block's tape state.
/// Live mode advances a SplitMix64 stream from the seed; replay mode serves
/// recorded values in order and refuses a program that draws more values
/// than the record holds (the test changed since the token was recorded).
#[derive(Debug, Clone)]
pub struct TapeState {
    /// SplitMix64 cursor (live mode).
    state: u64,
    /// Recorded values (`Some` = replay mode).
    recorded: Option<Vec<i64>>,
    /// Next recorded value (replay mode).
    cursor: usize,
    /// Every draw this run made, in order.
    draws: Vec<TapeDraw>,
}

impl TapeState {
    /// Live tape seeded by `seed` (the test's seed mixed with its label).
    pub fn live(seed: u64) -> Self {
        TapeState {
            state: seed,
            recorded: None,
            cursor: 0,
            draws: Vec::new(),
        }
    }

    /// Replay tape serving the recorded values. Used by the shrinker's judge
    /// and by `--replay` — one mechanism for both.
    pub fn recorded(values: Vec<i64>) -> Self {
        TapeState {
            state: 0,
            recorded: Some(values),
            cursor: 0,
            draws: Vec::new(),
        }
    }

    /// Draw a value in `0..n` through the live stream or the recorded list.
    pub fn draw_pick(&mut self, n: i64) -> Result<i64, String> {
        if n <= 0 {
            return Err(format!(
                "pick# needs a positive bound; got {n}. Pass an `Int` greater than zero."
            ));
        }
        let value = match self.next_recorded()? {
            Some(v) => {
                if v < 0 || v >= n {
                    return Err(format!(
                        "replay tape value {v} is out of range for `pick#({n})` — the test changed since the token was recorded"
                    ));
                }
                v
            }
            None => (splitmix64_next(&mut self.state) % n as u64) as i64,
        };
        self.draws.push(TapeDraw {
            kind: TapeDrawKind::Pick { n },
            value,
        });
        Ok(value)
    }

    /// Draw a value in `lo..=hi` through the live stream or the recorded list.
    pub fn draw_span(&mut self, lo: i64, hi: i64) -> Result<i64, String> {
        if lo > hi {
            return Err(format!(
                "span# needs lo <= hi; got span#({lo}, {hi}). Swap the bounds or use a non-empty range."
            ));
        }
        let span = (hi as i128 - lo as i128 + 1) as u64;
        let value = match self.next_recorded()? {
            Some(v) => {
                if v < lo || v > hi {
                    return Err(format!(
                        "replay tape value {v} is out of range for `span#({lo}, {hi})` — the test changed since the token was recorded"
                    ));
                }
                v
            }
            None => lo + (splitmix64_next(&mut self.state) % span) as i64,
        };
        self.draws.push(TapeDraw {
            kind: TapeDrawKind::Span { lo, hi },
            value,
        });
        Ok(value)
    }

    /// Next replay value, or `Ok(None)` in live mode.
    fn next_recorded(&mut self) -> Result<Option<i64>, String> {
        let Some(recorded) = &self.recorded else {
            return Ok(None);
        };
        let Some(v) = recorded.get(self.cursor).copied() else {
            return Err(
                "the test drew more tape values than the record holds — it changed since the token was recorded; re-record it"
                    .to_string(),
            );
        };
        self.cursor += 1;
        Ok(Some(v))
    }

    /// Every draw this run made.
    pub fn draws(&self) -> &[TapeDraw] {
        &self.draws
    }
}

/// SplitMix64 — the deterministic stream behind a live tape. Each draw is
/// a pure function of the seed and the draw index, so the same seed and
/// program produce the same values on every machine.
fn splitmix64_next(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// Sandboxed compile-time heap for pointer arithmetic and allocation.
/// 2026-07-12: Phase 3.0 — Bounds-checked read/write.
#[derive(Debug, Clone)]
pub struct VirtualHeap {
    allocations: BTreeMap<u64, HeapBlock>,
    literal_strings: HashMap<Vec<u8>, u64>,
    host_strings: HashMap<u64, u64>,
    next_address: u64,
    /// 2026-12-26 (blood-adoption P4): the seeded test block's tape, when
    /// one is active. Lives on the heap because `execute_intrinsic` receives
    /// it — the tape is interpreter state, not a Value variant.
    tape: Option<TapeState>,
}

#[derive(Debug, Clone)]
struct HeapBlock {
    bytes: Vec<u8>,
    read_only: bool,
}

impl VirtualHeap {
    pub fn new() -> Self {
        VirtualHeap {
            allocations: BTreeMap::new(),
            literal_strings: HashMap::new(),
            host_strings: HashMap::new(),
            next_address: 0x1000, // start at page-aligned address
            tape: None,
        }
    }

    /// 2026-12-26 (blood-adoption P4): start a live tape seeded by `seed`.
    pub fn start_tape(&mut self, seed: u64) {
        self.tape = Some(TapeState::live(seed));
    }

    /// 2026-12-26 (blood-adoption P4): start a replay tape serving `values`.
    pub fn replay_tape(&mut self, values: Vec<i64>) {
        self.tape = Some(TapeState::recorded(values));
    }

    /// 2026-12-26 (blood-adoption P4): every draw the active tape made.
    pub fn tape_draws(&self) -> Vec<TapeDraw> {
        self.tape
            .as_ref()
            .map(|t| t.draws().to_vec())
            .unwrap_or_default()
    }

    /// 2026-12-26 (blood-adoption P4): the active tape, if any.
    pub fn tape_mut(&mut self) -> Option<&mut TapeState> {
        self.tape.as_mut()
    }

    fn byte_address(&self, bytes: &InlineBytes) -> Option<u64> {
        match bytes.origin {
            ByteOrigin::Literal => self.literal_strings.get(&**bytes).copied(),
            ByteOrigin::Host(id) => self.host_strings.get(&id).copied(),
        }
    }

    /// Reload an addressed String when code has modified its header or bytes
    /// through a raw pointer. Unaddressed values need no heap read.
    fn refresh_bytes(&self, value: &mut Value) -> Result<(), crate::errors::RuntimeError> {
        if let Value::Bits(bytes) = value
            && let ByteOrigin::Host(id) = bytes.origin
            && let Some(&address) = self.host_strings.get(&id)
        {
            let payload = self.string_payload(address).ok_or_else(|| {
                crate::errors::RuntimeError::HeapError("invalid String backing storage".into())
            })?;
            if **bytes != *payload {
                bytes.bytes = payload.into();
            }
        }
        Ok(())
    }

    /// The native String ABI is an i64 byte length, the unmodified payload
    /// and a trailing zero. Both raw-word casts and projection refer to it.
    fn string_address(&mut self, bytes: &InlineBytes) -> u64 {
        if let Some(address) = self.byte_address(bytes) {
            return address;
        }
        let mut block = Vec::with_capacity(8 + bytes.len() + 1);
        block.extend_from_slice(&(bytes.len() as i64).to_le_bytes());
        block.extend_from_slice(bytes);
        block.push(0);
        let address = self.insert_block(block, matches!(bytes.origin, ByteOrigin::Literal));
        match bytes.origin {
            ByteOrigin::Literal => {
                self.literal_strings.insert(bytes.to_vec(), address);
            }
            ByteOrigin::Host(id) => {
                self.host_strings.insert(id, address);
            }
        }
        address
    }

    fn string_payload(&self, address: u64) -> Option<&[u8]> {
        let header = self.read(address, 8)?.try_into().ok()?;
        let length = usize::try_from(i64::from_le_bytes(header)).ok()?;
        self.read(address + 8, length)
    }

    /// Allocate a block of the given size. Returns virtual address.
    /// The allocation is zero-filled.
    pub fn allocate(&mut self, size: usize) -> u64 {
        self.insert_block(vec![0u8; size], false)
    }

    fn insert_block(&mut self, block: Vec<u8>, read_only: bool) -> u64 {
        let addr = self.next_address;
        self.next_address = (addr + block.len() as u64 + 16).next_multiple_of(8);
        self.allocations.insert(
            addr,
            HeapBlock {
                bytes: block,
                read_only,
            },
        );
        addr
    }

    /// Read bytes from the given address. Returns None if address not found
    /// or the read would go out of bounds.
    pub fn read(&self, addr: u64, size: usize) -> Option<&[u8]> {
        let (&base, block) = self.allocations.range(..=addr).next_back()?;
        let offset = usize::try_from(addr - base).ok()?;
        block.bytes.get(offset..offset.checked_add(size)?)
    }

    /// Write bytes inside one live, writable allocation.
    pub fn write(&mut self, addr: u64, data: &[u8]) -> Result<(), String> {
        let (&base, block) = self
            .allocations
            .range_mut(..=addr)
            .next_back()
            .ok_or("heap: address not allocated")?;
        let offset = usize::try_from(addr - base).map_err(|_| "heap: write out of bounds")?;
        let end = offset
            .checked_add(data.len())
            .ok_or("heap: write out of bounds")?;
        let target = block
            .bytes
            .get_mut(offset..end)
            .ok_or("heap: write out of bounds")?;
        if block.read_only {
            return Err("heap: cannot write to a String literal".into());
        }
        target.copy_from_slice(data);
        Ok(())
    }

    /// Free a previously allocated block. Returns error if not found.
    pub fn free(&mut self, addr: u64) -> Result<(), String> {
        let (&base, block) = self
            .allocations
            .range(..=addr)
            .next_back()
            .filter(|(base, block)| **base == addr || addr - **base < block.bytes.len() as u64)
            .ok_or("heap: address not found")?;
        if block.read_only {
            return Err("heap: cannot free a String literal".into());
        }
        self.allocations.remove(&base);
        Ok(())
    }

    /// Check if an address is allocated.
    pub fn contains(&self, addr: u64) -> bool {
        self.allocations.contains_key(&addr) || self.read(addr, 1).is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_atom_constructors() {
        assert_eq!(Value::int(42), Value::Atom(Atom::Int(42)));
        assert_eq!(Value::float(1.5), Value::Atom(Atom::Float(1.5)));
        assert_eq!(Value::bool(true), Value::Atom(Atom::Bool(true)));
        assert_eq!(Value::char('x'), Value::Atom(Atom::Char('x')));
    }

    #[test]
    fn test_atom_promotion_c_style() {
        assert_eq!(Value::bool(true).as_i64(), Some(1));
        assert_eq!(Value::bool(false).as_i64(), Some(0));
        assert_eq!(Value::char('A').as_i64(), Some(65));
        assert_eq!(Value::bool(true).as_f64(), Some(1.0));
        assert_eq!(Value::char('A').as_bool(), Some(true));
        assert!(Value::char('\0').as_bool() == Some(false));
    }

    #[test]
    fn test_atom_category_matches_protocol_dispatch() {
        let b = Value::bool(true);
        assert!(matches!(b, Value::Atom(Atom::Bool(true))));
        let c = Value::char('z');
        assert!(matches!(c, Value::Atom(Atom::Char('z'))));
    }

    #[test]
    fn test_value_as_i64() {
        let v = i64_to_bits(42);
        assert_eq!(v.as_i64(), Some(42));
    }

    #[test]
    fn test_value_as_f64() {
        let v = f64_to_bits(3.25);
        let result = v.as_f64().unwrap();
        assert!((result - 3.25).abs() < 1e-10);
    }

    #[test]
    fn test_value_as_bool() {
        assert!(bool_to_bits(true).as_bool().unwrap());
        assert!(!bool_to_bits(false).as_bool().unwrap());
    }

    #[test]
    fn test_virtual_heap_alloc_read_write() {
        let mut heap = VirtualHeap::new();
        let addr = heap.allocate(16);
        assert!(heap.contains(addr));

        heap.write(addr, &[1, 2, 3, 4]).unwrap();
        let data = heap.read(addr, 4).unwrap();
        assert_eq!(data, &[1, 2, 3, 4]);
    }

    #[test]
    fn test_virtual_heap_read_out_of_bounds() {
        let mut heap = VirtualHeap::new();
        let addr = heap.allocate(8);
        assert!(heap.read(addr, 16).is_none());
    }

    #[test]
    fn test_virtual_heap_write_out_of_bounds() {
        let mut heap = VirtualHeap::new();
        let addr = heap.allocate(4);
        assert!(heap.write(addr, &[0u8; 8]).is_err());
    }

    #[test]
    fn test_virtual_heap_free() {
        let mut heap = VirtualHeap::new();
        let addr = heap.allocate(8);
        heap.free(addr).unwrap();
        assert!(!heap.contains(addr));
    }

    #[test]
    fn test_virtual_heap_free_nonexistent() {
        let mut heap = VirtualHeap::new();
        assert!(heap.free(999).is_err());
    }

    #[test]
    fn test_virtual_heap_sequential_allocs_give_different_addresses() {
        let mut heap = VirtualHeap::new();
        let a1 = heap.allocate(8);
        let a2 = heap.allocate(8);
        assert_ne!(a1, a2);
    }

    #[test]
    fn test_virtual_heap_non_contained_address() {
        let heap = VirtualHeap::new();
        assert!(!heap.contains(0xDEAD));
    }

    #[test]
    fn test_zero_bits() {
        let v = zero_bits(4);
        assert_eq!(v.as_i64(), Some(0));
    }

    #[test]
    fn test_deref_unwraps_ref() {
        // Deref of a Ref returns the wrapped value.
        let mut heap = VirtualHeap::new();
        let mut bindings = std::collections::HashMap::new();
        let inner_val = Value::int(42);
        bindings.insert("x".to_string(), Value::Ref(Box::new(inner_val)));
        let expr = Expr::Deref(Box::new(Expr::Identifier("x".to_string())));
        let result = eval_expr(&expr, &mut heap, &mut bindings, &HashMap::new()).unwrap();
        assert_eq!(result.as_i64(), Some(42));
    }

    #[test]
    fn test_deref_non_ref_passthrough() {
        // Deref of a non-Ref value just returns the value as-is.
        let mut heap = VirtualHeap::new();
        let mut bindings = std::collections::HashMap::new();
        bindings.insert("x".to_string(), Value::int(42));
        let expr = Expr::Deref(Box::new(Expr::Identifier("x".to_string())));
        let result = eval_expr(&expr, &mut heap, &mut bindings, &HashMap::new()).unwrap();
        assert_eq!(result.as_i64(), Some(42));
    }

    #[test]
    fn test_addrof_wraps_in_mutable_pointer() {
        // AddrOf of a place returns a live pointer sharing the binding's cell,
        // so a callee parameter can mutate the caller's storage.
        let mut heap = VirtualHeap::new();
        let mut bindings = std::collections::HashMap::new();
        bindings.insert("x".to_string(), Value::int(42));
        let expr = Expr::AddrOf(Box::new(Expr::Identifier("x".to_string())));
        let result = eval_expr(&expr, &mut heap, &mut bindings, &HashMap::new()).unwrap();
        match result {
            Value::Pointer {
                cell,
                indices,
                len,
                readonly,
            } => {
                assert_eq!(cell.borrow().as_i64(), Some(42));
                assert!(indices.is_empty());
                assert_eq!(len, None);
                assert!(!readonly);
            }
            other => panic!("expected Pointer, got {:?}", other),
        }
    }

    #[test]
    fn test_addrof_deref_roundtrip() {
        // *(x) wraps then unwraps.
        let mut heap = VirtualHeap::new();
        let mut bindings = std::collections::HashMap::new();
        bindings.insert("x".to_string(), Value::int(99));
        let addrof = Expr::AddrOf(Box::new(Expr::Identifier("x".to_string())));
        let deref = Expr::Deref(Box::new(addrof));
        let result = eval_expr(&deref, &mut heap, &mut bindings, &HashMap::new()).unwrap();
        assert_eq!(result.as_i64(), Some(99));
    }

    // ── init seeding reference (2026-08-09, Phase 2) ──────────────────

    fn parse_program(src: &str) -> Vec<crate::ast::TopLevel> {
        let tokens = crate::lexer::tokenize(src).unwrap();
        let mut p = crate::parser::Parser::new(tokens, src);
        p.parse_program().unwrap()
    }

    #[test]
    fn loaded_derived_defns_resolve_in_top_level_and_member_scopes() {
        let program = parse_program(
            "defn ref(x: Int) -> Int { term x + 1; };\n\
             defn g(a: Int) -> Int := ref;\n\
             defn f(b: Int) -> Int := g;\n\
             defn helper(a: Box, x: Int) -> Int { term x + 100; };\n\
             obj Box { v: Int; defn add(this: Box, x: Int) -> Int := helper; };\n",
        );
        let mut interp = Interpreter::new();
        interp.load_program(&program);
        let two = [Value::Atom(Atom::Int(2))];
        assert_eq!(
            interp.call_function("f", &two).unwrap().as_i64(),
            Some(3),
            "a derived chain executes the reference body"
        );
        let five = [Value::Atom(Atom::Int(5))];
        assert_eq!(interp.call_function("g", &five).unwrap().as_i64(), Some(6));
        let method = interp.functions.get("Box::add").expect("member registered");
        assert_eq!(
            method.body.len(),
            1,
            "a derived member body resolves to its reference call"
        );
    }

    /// 2026-10-05 (callable-txn convergence): a `txn` LOOPS until its
    /// postcondition holds — the reference must match codegen (Rule 5). The
    /// old registration ran the body once, so a loop txn returned after one
    /// iteration.
    #[test]
    fn callable_txn_converges() {
        let program = parse_program(
            "txn sum_to(n: Int, i: Int, acc: Int)\n\
                 [i < n][i == n]\n\
                 -> Int\n\
             {\n\
                 acc = acc + i;\n\
                 i = i + 1;\n\
                 term acc;\n\
             };\n",
        );
        let mut interp = Interpreter::new();
        interp.load_program(&program);
        let v = interp
            .call_function(
                "sum_to",
                &[
                    Value::Atom(Atom::Int(5)),
                    Value::Atom(Atom::Int(0)),
                    Value::Atom(Atom::Int(0)),
                ],
            )
            .unwrap();
        assert_eq!(v.as_i64(), Some(10), "sum_to(5,0,0) must converge to 10");
    }

    #[test]
    fn packed_struct_fields_round_trip_in_interpreter() {
        // 2026-08-13 (pack): the interpreter models structs as layout-free
        // named products — a `pack struct` program must run and return the
        // semantic field values (the backend adds the physical bit-packing;
        // both agree on the value domain).
        let program = parse_program(
            "pack struct Nib { a: Bits<12>; b: Bits<4>; c: Bits<8>; };\n\
             defn pkmix() -> Int {\n\
               let n: Nib = Nib { a: 0xABC as Bits<12>, b: 0xF as Bits<4>, c: 0xFF as Bits<8> };\n\
               term (n.a as Int) + (n.b as Int) * 5 + (n.c as Int) * 11;\n\
             };\n",
        );
        let mut interp = Interpreter::new();
        interp.load_program(&program);
        let v = interp.call_function("pkmix", &[]).unwrap();
        assert_eq!(v.as_i64(), Some(0xABC + 0xF * 5 + 0xFF * 11));
    }

    /// 2026-09-02 (plan fundamental-parent-membership): Float16 arithmetic
    /// runs in the reference interpreter through the dynamic f64 model —
    /// exact f16-representable inputs (guaranteed by the typechecker's
    /// literal-exactness gate) yield exact results. The interpreter has no
    /// type-directed narrowing for ANY width (Int8 is i64 too — the
    /// deliberate dynamic model); the compiled backend rounds to f16 at
    /// storage. For add/sub/mul of f16-exact values the two agree
    /// bit-for-bit (f64 compute of f16-exact operands is exact; a single
    /// final rounding in the backend lands on the same value).
    #[test]
    fn float16_arithmetic_is_exact_in_the_reference() {
        let program = parse_program(
            "type Float16 : Float { spec MaxBits: 16; spec Alignment: 2; };\n\
             defn add16() -> Float16 {\n\
               let a: Float16 = 1.5;\n\
               let b: Float16 = 2.25;\n\
               term a + b;\n\
             };\n\
             defn mul16() -> Float16 {\n\
               let a: Float16 = 1.5;\n\
               let b: Float16 = 2.0;\n\
               term a * b;\n\
             };\n",
        );
        let mut interp = Interpreter::new();
        interp.load_program(&program);
        let v = interp.call_function("add16", &[]).unwrap();
        assert_eq!(v.as_f64(), Some(3.75), "1.5 + 2.25 must be exactly 3.75");
        let v = interp.call_function("mul16", &[]).unwrap();
        assert_eq!(v.as_f64(), Some(3.0), "1.5 * 2.0 must be exactly 3.0");
    }

    #[test]
    fn trap_statement_aborts_interpreter() {
        // 2026-08-13 (layout-keywords plan Phase 4): `trap;` raises the abort
        // diagnostic in the reference interpreter (SPEC §8.8), mirroring the
        // LLVM `llvm.trap` + `unreachable` sequence.
        let program = parse_program("defn f() -> Int {\n  trap;\n  term 1;\n};\n");
        let mut interp = Interpreter::new();
        interp.load_program(&program);
        let err = interp.call_function("f", &[]).unwrap_err();
        assert!(
            matches!(err, crate::errors::RuntimeError::Trap),
            "trap; must raise RuntimeError::Trap, got {err}"
        );
    }

    #[test]
    fn halt_statement_raises_halt() {
        // 2026-09-06 (halt slice): `halt;` — the bare-metal stop — the
        // program stops here; check mode reports RuntimeError::Halt (the
        // backend emits the wfi spin loop on ARM-family targets, the trap
        // abort elsewhere).
        let program = parse_program("defn f() -> Int {\n  halt;\n  term 1;\n};\n");
        let mut interp = Interpreter::new();
        interp.load_program(&program);
        let err = interp.call_function("f", &[]).unwrap_err();
        assert!(
            matches!(err, crate::errors::RuntimeError::Halt),
            "halt; must raise RuntimeError::Halt, got {err}"
        );
    }

    #[test]
    fn init_value_form_seeds_and_reads() {
        // Value form: the expr is evaluated once and the name resolves.
        let program = parse_program("init BufSize: Int = 64;\n");
        let mut interp = Interpreter::new();
        interp.load_program(&program);
        assert_eq!(
            interp.state.get("BufSize").and_then(|v| v.as_i64()),
            Some(64)
        );
        let expr = Expr::Identifier("BufSize".into());
        let v = interp.eval_expr(&expr).unwrap();
        assert_eq!(v.as_i64(), Some(64));
    }

    #[test]
    fn init_body_form_term_yields_seed() {
        // Body form: statements run once; `term <expr>` yields the seed.
        let program = parse_program("init Layout: [16 | 32 | 64] Int { term 32; };\n");
        let mut interp = Interpreter::new();
        interp.load_program(&program);
        assert_eq!(
            interp.state.get("Layout").and_then(|v| v.as_i64()),
            Some(32)
        );
    }

    #[test]
    fn init_reassign_is_a_runtime_error() {
        // The reference: a write to a seeded init is rejected at runtime too.
        let program = parse_program("init BufSize: Int = 64;\n");
        let mut interp = Interpreter::new();
        interp.load_program(&program);
        let stmt = Statement::Assign(Expr::Identifier("BufSize".into()), Expr::Decimal(128));
        let err = interp.exec_stmt(&stmt).unwrap_err();
        assert!(
            format!("{}", err).contains("immutable for the run"),
            "expected ImmutableInit, got {err}"
        );
    }

    #[test]
    fn duplicate_init_seed_is_a_runtime_error() {
        // Set-once: seeding the same init twice is an error.
        let program = parse_program("init BufSize: Int = 64;\ninit BufSize: Int = 128;\n");
        let mut interp = Interpreter::new();
        let err = interp.seed_inits(&program).unwrap_err();
        assert!(
            format!("{}", err).contains("immutable for the run"),
            "expected ImmutableInit, got {err}"
        );
    }

    // ── 2026-08-09 (Phase 10): defer cleanup ─────────────────────────

    #[test]
    fn defer_runs_lifo_on_normal_termination() {
        // `defer` bodies run LIFO on normal termination (fall-through past the
        // body or explicit term). The reference: cleanup once, inner-first.
        let program = parse_program(
            "defn f() -> Int {\n\
             \x20 defer { let _d1: Int = 1; };\n\
             \x20 let r: Int = 7;\n\
             \x20 term r;\n\
             };",
        );
        let mut interp = Interpreter::new();
        interp.load_program(&program);
        // The defer registers; after a term the stack drains (empty = ran).
        let v = interp.call_function("f", &[]).unwrap();
        assert_eq!(v.as_i64(), Some(7));
        assert!(
            interp.defer_stack.is_empty(),
            "defers must drain after term"
        );
    }

    #[test]
    fn defer_registers_then_flushes() {
        let program = parse_program("defn f() -> Int { defer { term 1; }; term 2; };");
        let mut interp = Interpreter::new();
        interp.load_program(&program);
        interp.call_function("f", &[]).unwrap();
        assert!(
            interp.defer_stack.is_empty(),
            "defer stack must be empty after the firing completes"
        );
    }

    // ── 2026-08-09 (Phase 10): task spawn / await ────────────────────

    #[test]
    fn task_spawn_runs_inline_and_await_reads_result() {
        // 2026-08-23 (async Phase A2): LAZY execution — spawn captures the
        // fn+args as a Ready task entry; the first `await` triggers execution
        // and returns the real result. The spawn handle is a task-id marker.
        let program = parse_program("defn compute(x: Int) -> Int { term x * 2; };");
        let mut interp = Interpreter::new();
        interp.load_program(&program);
        // Spawn creates a Ready task entry, returns a task-id marker.
        let handle = interp
            .eval_expr(&Expr::Spawn {
                type_name: "compute".to_string(),
                args: vec![Expr::Decimal(21)],
                storage: crate::ast::SpawnStorage::Pooled,
            })
            .unwrap();
        let task_id = handle.as_i64().expect("handle is task-id Int");
        assert!(task_id >= 0, "task id is non-negative");
        // Verify the task table has a Ready entry (thread-local mirror).
        let snapshot = crate::interpreter::task_table_snapshot().unwrap();
        assert_eq!(
            snapshot.get(&(task_id as u64)).map(|e| e.status.clone()),
            Some(crate::interpreter::TaskStatus::Ready),
            "spawn must register a Ready task"
        );
        // Bind the handle, then await triggers lazy execution.
        interp.state.insert("t".to_string(), handle);
        let awaited = interp
            .eval_expr(&Expr::Await(Box::new(Expr::Identifier("t".to_string()))))
            .unwrap();
        assert_eq!(
            awaited.as_i64(),
            Some(42),
            "await must yield the task result"
        );
        // After await, the table shows Done.
        let snapshot = crate::interpreter::task_table_snapshot().unwrap();
        assert_eq!(
            snapshot.get(&(task_id as u64)).map(|e| e.status.clone()),
            Some(crate::interpreter::TaskStatus::Done),
            "await must transition the task to Done"
        );
    }

    // ── 2026-08-26 (async Phase B): port wake / block / cancel ────────
    // SPEC §12.2: a task reading an unready port suspends; firing the port
    // re-marks it Ready; `free` cancels so no executor resurrects it.

    /// Fresh unready event slot — the consumer-side wire.
    fn unready_port() -> Value {
        Value::EventQ(std::rc::Rc::new(std::cell::RefCell::new(EventSlot {
            ready: false,
            payload: None,
            waiters: Vec::new(),
        })))
    }

    fn status_of(id: u64) -> Option<TaskStatus> {
        task_table_snapshot().and_then(|t| t.get(&id).map(|e| e.status.clone()))
    }

    fn damage_literal(amount: i64) -> Expr {
        Expr::StructLiteral {
            type_name: "Damage".to_string(),
            fields: vec![("amount".to_string(), Expr::Decimal(amount))],
            specs: Vec::new(),
        }
    }

    fn fire_stmt(target: &str, amount: i64) -> Statement {
        Statement::ArrowAssign {
            target: Some(Box::new(Expr::Identifier(target.to_string()))),
            value: Box::new(damage_literal(amount)),
            consume: false,
        }
    }

    #[test]
    fn blocked_read_suspends_then_fire_wakes() {
        let program = parse_program(
            "struct Damage { amount: Int }; \
             defn consume(d: Damage) -> Int { term d.amount; };",
        );
        let mut interp = Interpreter::new();
        interp.load_program(&program);
        interp.state.insert("wire".to_string(), unready_port());
        let handle = interp
            .eval_expr(&Expr::Spawn {
                type_name: "consume".to_string(),
                args: vec![Expr::Identifier("wire".to_string())],
                storage: crate::ast::SpawnStorage::Pooled,
            })
            .unwrap();
        let tid = handle.as_i64().unwrap() as u64;
        interp.state.insert("t".to_string(), handle.clone());
        let await_t = || Expr::Await(Box::new(Expr::Identifier("t".to_string())));

        // Await #1: the only runnable task blocks on the unready port. The
        // pool empties → await returns the HANDLE (deadlock posture, no
        // hang) and the task sits in Waiting.
        let first = interp.eval_expr(&await_t()).unwrap();
        assert_eq!(first, handle, "blocked pool returns the handle");
        assert_eq!(status_of(tid), Some(TaskStatus::Waiting), "block suspends");

        // Top-level fire: wire <- Damage{amount:42}; wakes the waiter.
        let fired = eval_statement(
            &fire_stmt("wire", 42),
            &mut interp.heap,
            &mut interp.state,
            &interp.functions,
        );
        assert!(fired.is_ok());
        assert_eq!(
            status_of(tid),
            Some(TaskStatus::Ready),
            "fire must wake the blocked task"
        );

        // Await #2: the SAME segment re-runs from its head — the read now
        // succeeds — and yields the payload member.
        let v = interp.eval_expr(&await_t()).unwrap();
        assert_eq!(v.as_i64(), Some(42), "post-wake read sees the payload");
        assert_eq!(status_of(tid), Some(TaskStatus::Done));
    }

    #[test]
    fn single_await_drives_producer_wake_chain() {
        // The acceptance shape: one await(consumer) interleaves BOTH tasks —
        // the consumer blocks, the producer's fire revives it mid-loop. The
        // result 7 is reachable ONLY if produce executed between consume's
        // block and its completion.
        let program = parse_program(
            "struct Damage { amount: Int }; \
             defn consume(d: Damage) -> Int { term d.amount; }; \
             defn produce(p: Damage) -> Int { p <- Damage{amount:7}; term 1; };",
        );
        let mut interp = Interpreter::new();
        interp.load_program(&program);
        interp.state.insert("wire".to_string(), unready_port());
        for (name, fname) in [("c", "consume"), ("p", "produce")] {
            let h = interp
                .eval_expr(&Expr::Spawn {
                    type_name: fname.to_string(),
                    args: vec![Expr::Identifier("wire".to_string())],
                    storage: crate::ast::SpawnStorage::Pooled,
                })
                .unwrap();
            interp.state.insert(name.to_string(), h);
        }
        let v = interp
            .eval_expr(&Expr::Await(Box::new(Expr::Identifier("c".to_string()))))
            .unwrap();
        assert_eq!(v.as_i64(), Some(7), "producer's fire fed the consumer");
        // Both sides finished; nothing left schedulable.
        assert!(collect_runnable().is_empty(), "no zombie tasks remain");
    }

    #[test]
    fn free_cancels_ready_and_blocked_tasks() {
        let program = parse_program(
            "struct Damage { amount: Int }; \
             defn slow(d: Damage) -> Int { yield; term d.amount; };",
        );
        let mut interp = Interpreter::new();
        interp.load_program(&program);
        interp.state.insert("wire".to_string(), unready_port());

        // (a) free BEFORE any execution: never runs.
        let h1 = interp
            .eval_expr(&Expr::Spawn {
                type_name: "slow".to_string(),
                args: vec![Expr::Identifier("wire".to_string())],
                storage: crate::ast::SpawnStorage::Pooled,
            })
            .unwrap();
        let t1 = h1.as_i64().unwrap() as u64;
        interp.state.insert("t1".to_string(), h1);
        eval_statement(
            &Statement::FreeHint("t1".to_string()),
            &mut interp.heap,
            &mut interp.state,
            &interp.functions,
        )
        .unwrap();
        assert_eq!(status_of(t1), Some(TaskStatus::Cancelled));

        // (b) free AFTER a block: Waiting → Cancelled.
        let h2 = interp
            .eval_expr(&Expr::Spawn {
                type_name: "slow".to_string(),
                args: vec![Expr::Identifier("wire".to_string())],
                storage: crate::ast::SpawnStorage::Pooled,
            })
            .unwrap();
        let t2 = h2.as_i64().unwrap() as u64;
        interp.state.insert("t2".to_string(), h2);
        interp
            .eval_expr(&Expr::Await(Box::new(Expr::Identifier("t2".to_string()))))
            .unwrap();
        assert_eq!(status_of(t2), Some(TaskStatus::Waiting));
        eval_statement(
            &Statement::FreeHint("t2".to_string()),
            &mut interp.heap,
            &mut interp.state,
            &interp.functions,
        )
        .unwrap();

        // Firing the port must NOT resurrect either task.
        eval_statement(
            &fire_stmt("wire", 99),
            &mut interp.heap,
            &mut interp.state,
            &interp.functions,
        )
        .unwrap();
        assert_eq!(status_of(t1), Some(TaskStatus::Cancelled));
        assert_eq!(status_of(t2), Some(TaskStatus::Cancelled));
        assert!(collect_runnable().is_empty(), "freed tasks never schedule");

        // Await of a freed handle returns the handle, not a result. The
        // binding is gone (freed locals read as errors), so await the raw
        // task id.
        let v = interp
            .eval_expr(&Expr::Await(Box::new(Expr::Decimal(t1 as i64))))
            .unwrap();
        assert_ne!(v.as_i64(), Some(99), "a cancelled task has no result");
    }

    #[test]
    fn unready_read_outside_task_stays_strict() {
        // Top-level reads keep the SPEC §9.5 gate:::Ready first, else error.
        let mut interp = Interpreter::new();
        interp.state.insert("wire".to_string(), unready_port());
        let err = interp
            .eval_expr(&Expr::Field(
                Box::new(Expr::Identifier("wire".to_string())),
                "amount".to_string(),
            ))
            .unwrap_err();
        match err {
            RuntimeError::TypeError { found, .. } => {
                assert!(found.contains("not Ready"), "{found}");
            }
            other => panic!("expected TypeError, got {:?}", other),
        }
    }

    #[test]
    fn registration_presplits_segments_before_port_reads() {
        // Plan §4: the blocking read must HEAD its segment so the post-wake
        // re-run never repeats side effects that preceded it. The fire below
        // is NOT a param-field read (bare identifier target) → segment 0;
        // `term d.amount` is → boundary before it.
        let program = parse_program(
            "struct Damage { amount: Int }; \
             defn job(d: Damage, o: Damage) -> Int { o <- Damage{amount:1}; term d.amount; };",
        );
        let body = program
            .iter()
            .filter_map(|i| match i {
                TopLevel::Definition(def) => Some(def.body.clone()),
                _ => None,
            })
            .next()
            .expect("job parsed");
        // The registration mirror is seeded per program — load first.
        Interpreter::new().load_program(&program);
        register_pending_task(
            9_001,
            "job".to_string(),
            Vec::new(),
            body,
            &["d".to_string(), "o".to_string()],
        );
        let (segments, current) = take_task_segments(9_001).expect("registered");
        assert_eq!(current, 0);
        assert_eq!(segments.len(), 2, "fire | port-read split");
        assert!(
            matches!(segments[0][0], Statement::ArrowAssign { .. }),
            "segment 0 heads with the side effect"
        );
        assert!(
            matches!(segments[1][0], Statement::Term(Some(_))),
            "segment 1 HEADS with the blocking read"
        );
    }

    #[test]
    fn coll_count_and_capacity_intrinsic_parity() {
        // The interpreter's coll value is a Product with no capacity concept
        // (SPEC §8.10, §3.6): a 21-element coll holds 21 fields exactly. The
        // backend grows past the default cap (16) and must hold the same 21
        // elements — `Count#` agrees on both, and `Capacity#(product)` is its
        // field count (a Vec is exact-fit). The >16 count is the grow-on-full
        // parity anchor: pre-fix the backend wrote OOB past the 16-slot buffer.
        let program = parse_program(
            "coll obj MyQueue { data: Ptr<Int>; };\n\
             defn fill() -> Int {\n\
               let q: MyQueue = [0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20];\n\
               let n: Int = q.Count#();\n\
               let cap: Int = Capacity#(q);\n\
               let sum: Int = 0;\n\
               foreach x in q { sum = sum + x; };\n\
               term n + cap + sum;\n\
             };\n",
        );
        let mut interp = Interpreter::new();
        interp.load_program(&program);
        let v = interp.call_function("fill", &[]).unwrap();
        assert_eq!(
            v.as_i64(),
            Some(21 + 21 + 210),
            "Count# 21 + Capacity# 21 (exact-fit) + sum 0..=20 = 210"
        );
    }

    #[test]
    fn coll_struct_literal_semantics_parity() {
        // 2026-08-16 (Phase 3a): a fixed `coll struct` is a Product in the
        // interpreter (a list literal's value). Count# == element count == N,
        // Capacity# == N (exact-fit), foreach sums the elements. The backend's
        // inline-array coll struct must agree on every observable.
        let program = parse_program(
            "coll struct Fixed { data: Int[4]; };\n\
             defn fill() -> Int {\n\
               let f: Fixed = [1, 2, 3, 4];\n\
               let n: Int = f.Count#();\n\
               let cap: Int = Capacity#(f);\n\
               let sum: Int = 0;\n\
               foreach x in f { sum = sum + x; };\n\
               term n + cap + sum;\n\
             };\n",
        );
        let mut interp = Interpreter::new();
        interp.load_program(&program);
        let v = interp.call_function("fill", &[]).unwrap();
        assert_eq!(
            v.as_i64(),
            Some(4 + 4 + 10),
            "Count# 4 + Capacity# 4 (fixed N) + sum 1+2+3+4 = 10 → 18"
        );
    }
}

/// 2026-08-23 (async A1): read-only snapshot of the thread-local task table.
pub fn task_table_snapshot() -> Option<HashMap<u64, TaskEntry>> {
    TASK_TABLE.with(|t| t.borrow().clone())
}

/// 2026-08-23 (async Phase A3): take segments + current position for
/// execution. Called by await before running the task's next segment.
pub fn take_task_segments(id: u64) -> Option<(Vec<Vec<Statement>>, usize)> {
    TASK_TABLE.with(|t| {
        let mut table_ref = t.borrow_mut();
        let table = table_ref.as_mut()?;
        let entry = table.get_mut(&id)?;
        if entry.status == TaskStatus::Ready || entry.status == TaskStatus::Yielded {
            Some((entry.segments.clone(), entry.current_segment))
        } else {
            None
        }
    })
}

/// 2026-08-23 (async Phase A3): advance the segment counter after executing.
pub fn advance_segment(id: u64) {
    TASK_TABLE.with(|t| {
        if let Some(table) = t.borrow_mut().as_mut() {
            if let Some(entry) = table.get_mut(&id) {
                entry.current_segment += 1;
                if entry.current_segment < entry.segments.len() {
                    entry.status = TaskStatus::Yielded;
                }
            }
        }
    });
}

/// 2026-08-23 (async Phase A3): mark a task as Done.
pub fn mark_done(id: u64) {
    TASK_TABLE.with(|t| {
        if let Some(table) = t.borrow_mut().as_mut() {
            if let Some(entry) = table.get_mut(&id) {
                entry.status = TaskStatus::Done;
            }
        }
    });
}

// ── 2026-08-23 (async Phase A3 restored): scheduler helpers ────────────

/// Collect runnable tasks (Ready/Yielded) in id order for round-robin.
pub fn collect_runnable() -> Vec<(u64, String, Vec<Value>, Vec<Vec<Statement>>, usize)> {
    TASK_TABLE.with(|t| {
        let table_ref = t.borrow();
        let Some(table) = table_ref.as_ref() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let mut ids: Vec<&u64> = table.keys().collect();
        ids.sort();
        for id in ids {
            let entry = &table[id];
            if entry.status == TaskStatus::Ready || entry.status == TaskStatus::Yielded {
                out.push((
                    *id,
                    entry.fn_name.clone(),
                    entry.pending_args.clone().unwrap_or_default(),
                    entry.segments.clone(),
                    entry.current_segment,
                ));
            }
        }
        out
    })
}

/// Check whether a task has reached Done status.
pub fn task_is_done(id: u64) -> bool {
    TASK_TABLE.with(|t| {
        t.borrow()
            .as_ref()
            .and_then(|table| table.get(&id))
            .map(|e| e.status == TaskStatus::Done)
            .unwrap_or(false)
    })
}

/// Get a completed task's result.
pub fn get_task_result(id: u64) -> Option<Value> {
    TASK_TABLE.with(|t| {
        t.borrow()
            .as_ref()
            .and_then(|table| table.get(&id))
            .and_then(|e| e.result.clone())
    })
}

/// Advance a specific task's segment counter; returns true when fully done.
pub fn advance_segment_status(id: u64) -> bool {
    TASK_TABLE.with(|t| {
        let mut table_ref = t.borrow_mut();
        let Some(table) = table_ref.as_mut() else {
            return false;
        };
        if let Some(entry) = table.get_mut(&id) {
            entry.current_segment += 1;
            if entry.current_segment >= entry.segments.len() {
                entry.status = TaskStatus::Done;
                return true;
            }
            entry.status = TaskStatus::Yielded;
            return false;
        }
        false
    })
}

/// Store a task's final result.
pub fn store_task_result(id: u64, result: Value) {
    TASK_TABLE.with(|t| {
        if let Some(table) = t.borrow_mut().as_mut() {
            if let Some(entry) = table.get_mut(&id) {
                entry.result = Some(result);
                entry.status = TaskStatus::Done;
            }
        }
    });
}

// ── 2026-08-26 (async Phase B): event wake / block / cancel ────────────

/// 2026-08-26 (Phase B): the current task blocks reading an unready slot —
/// register it as a waiter and mark `Waiting`. Called from Field-on-EventQ
/// when `CURRENT_TASK` is set. The segment executor catches the resulting
/// `TaskBlocked` WITHOUT advancing the segment, so post-wake the same
/// segment re-runs (its read now succeeds — level-triggered, SPEC §12.2).
pub fn block_current_task_on_slot(slot: &std::rc::Rc<std::cell::RefCell<EventSlot>>) {
    let Some(tid) = current_task_id() else { return };
    slot.borrow_mut().waiters.push(tid);
    TASK_TABLE.with(|t| {
        if let Some(table) = t.borrow_mut().as_mut() {
            if let Some(entry) = table.get_mut(&tid) {
                entry.status = TaskStatus::Waiting;
            }
        }
    });
}

/// 2026-08-26 (Phase B): a producer fired this slot — drain waiters,
/// flipping each still-`Waiting` task back to `Ready`. Cancelled/Done ids
/// are skipped (a freed task never resurrects). Call AFTER releasing the
/// slot's `borrow_mut` (the fire path holds one).
pub fn fire_slot_wake(slot: &std::rc::Rc<std::cell::RefCell<EventSlot>>) {
    let waiters = std::mem::take(&mut slot.borrow_mut().waiters);
    if waiters.is_empty() {
        return;
    }
    TASK_TABLE.with(|t| {
        if let Some(table) = t.borrow_mut().as_mut() {
            for tid in waiters {
                if let Some(entry) = table.get_mut(&tid) {
                    if entry.status == TaskStatus::Waiting {
                        entry.status = TaskStatus::Ready;
                    }
                }
            }
        }
    });
}

/// 2026-08-26 (Phase B): runtime cancellation. `free t;` removes the local,
/// but the table entry stayed schedulable — other awaits' round-robins
/// would run a task nobody can observe. Mark `Cancelled` so every executor
/// skips it permanently.
pub fn cancel_task(id: u64) {
    TASK_TABLE.with(|t| {
        if let Some(table) = t.borrow_mut().as_mut() {
            if let Some(entry) = table.get_mut(&id) {
                if !matches!(entry.status, TaskStatus::Done | TaskStatus::Cancelled) {
                    entry.status = TaskStatus::Cancelled;
                }
            }
        }
    });
}

/// 2026-08-26 (Phase B): store a final result AND transition to Done
/// atomically. The A3 code stored transiently after every segment pass —
/// `task_is_done` briefly lied mid-round; with blocked tasks in the pool a
/// transient Done could skip a not-yet-woken task's turn.
pub fn mark_done_with_result(id: u64, result: Value) {
    TASK_TABLE.with(|t| {
        if let Some(table) = t.borrow_mut().as_mut() {
            if let Some(entry) = table.get_mut(&id) {
                entry.result = Some(result);
                entry.status = TaskStatus::Done;
            }
        }
    });
}

// ── 2026-08-26 (Phase B2): cell runtime ────────────────────────────────

#[cfg(test)]
mod cell_b2_tests {
    use super::*;

    fn parse_program(src: &str) -> Vec<TopLevel> {
        let tokens = crate::lexer::tokenize(src).unwrap();
        let mut p = crate::parser::Parser::new(tokens, src);
        p.parse_program().unwrap()
    }

    fn bindings_instance(
        interp: &Interpreter,
    ) -> std::rc::Rc<std::cell::RefCell<HashMap<String, Value>>> {
        match interp.state.get("src").expect("instance bound") {
            Value::Instance { fields, .. } => fields.clone(),
            other => panic!("not an instance: {:?}", std::mem::discriminant(other)),
        }
    }

    #[test]
    fn cell_spawn_wires_ports_and_dispatches_members() {
        let program = parse_program(
            "struct Sample { value: Int }; \
             cell Source() -> evt: Event<Sample> { \
                 count: Int; \
                 txn emit(v: Int) -> Bool { count = count + 1; evt <- Sample{value:v}; term true; } \
             };",
        );
        let mut interp = Interpreter::new();
        interp.load_program(&program);
        // Cell spawn constructs an instance with a fresh unready OUT port.
        let h = interp
            .eval_expr(&Expr::Spawn {
                type_name: "Source".to_string(),
                args: vec![],
                storage: crate::ast::SpawnStorage::Pooled,
            })
            .unwrap();
        interp.state.insert("src".to_string(), h.clone());
        match &h {
            Value::Instance { type_name, fields } => {
                assert_eq!(type_name, "Source");
                let f = fields.borrow();
                let unready = matches!(&f["evt"], Value::EventQ(q) if !q.borrow().ready);
                assert!(unready, "out port starts unready");
                assert!(f.contains_key("count"), "field defaulted");
            }
            other => panic!("expected instance, got {:?}", std::mem::discriminant(other)),
        }
        // Member dispatch mutates state and fires the port.
        let fired = interp
            .eval_expr(&Expr::MethodCall(
                Box::new(Expr::Identifier("src".to_string())),
                "emit".to_string(),
                vec![Expr::Decimal(42)],
                None,
            ))
            .unwrap();
        assert_eq!(fired.as_i64(), Some(1), "txn returns true (Bool as 1)");
        let src = bindings_instance(&interp);
        {
            let f = src.borrow();
            assert_eq!(
                f.get("count").and_then(|v| v.as_i64()),
                Some(1),
                "slot write-back"
            );
            if let Some(Value::EventQ(q)) = f.get("evt") {
                let slot = q.borrow();
                assert!(slot.ready, "emit fired the port");
                match &slot.payload {
                    Some(Value::Product { fields, names }) => {
                        let i = names.as_ref().unwrap().iter().position(|n| n == "value");
                        assert_eq!(i.map(|i| fields[i].as_i64()), Some(Some(42)));
                    }
                    other => panic!("payload shape {:?}", other.is_some()),
                }
            } else {
                panic!("out port missing");
            }
        }
    }

    #[test]
    fn phase_b_consumer_wakes_through_cell_port() {
        // The B2 acceptance composition: consumer blocks on the CELL's out
        // port; a producer TASK drives the cell txn whose fire wakes it. One
        // await interleaves both through the Phase B round-robin.
        let program = parse_program(
            "struct Sample { value: Int }; \
             cell Source() -> evt: Event<Sample> { \
                 count: Int; \
                 txn emit(v: Int) -> Bool { count = count + 1; evt <- Sample{value:v}; term true; } \
             }; \
             defn consume(d: Sample) -> Int { term d.value; }; \
             defn produce(s: Source) -> Int { term s.emit(9); };",
        );
        let mut interp = Interpreter::new();
        interp.load_program(&program);
        let h = interp
            .eval_expr(&Expr::Spawn {
                type_name: "Source".to_string(),
                args: vec![],
                storage: crate::ast::SpawnStorage::Pooled,
            })
            .unwrap();
        interp.state.insert("src".to_string(), h);

        // Wire extraction: src.out yields the SHARED EventQ handle.
        let wire = interp
            .eval_expr(&Expr::Field(
                Box::new(Expr::Identifier("src".to_string())),
                "evt".to_string(),
            ))
            .unwrap();
        interp.state.insert("wire".to_string(), wire);

        for (name, fname, arg) in [("c", "consume", "wire"), ("p", "produce", "src")] {
            let th = interp
                .eval_expr(&Expr::Spawn {
                    type_name: fname.to_string(),
                    args: vec![Expr::Identifier(arg.to_string())],
                    storage: crate::ast::SpawnStorage::Pooled,
                })
                .unwrap();
            interp.state.insert(name.to_string(), th);
        }
        let v = interp
            .eval_expr(&Expr::Await(Box::new(Expr::Identifier("c".to_string()))))
            .unwrap();
        assert_eq!(v.as_i64(), Some(9), "cell fire woke the blocked consumer");

        // Both tasks Done; the cell's count ticked exactly once.
        let snapshot = task_table_snapshot().unwrap();
        assert!(snapshot.values().all(|e| e.status == TaskStatus::Done));
        let inst = bindings_instance(&interp);
        assert_eq!(inst.borrow().get("count").and_then(|v| v.as_i64()), Some(1));
    }
}

#[cfg(test)]
mod phase_c_probe_tests {
    use super::*;

    fn parse_program(src: &str) -> Vec<TopLevel> {
        let tokens = crate::lexer::tokenize(src).unwrap();
        let mut p = crate::parser::Parser::new(tokens, src);
        p.parse_program().unwrap()
    }

    #[test]
    fn locals_die_at_a_yield_boundary() {
        // Reference rule (SPEC §12.2, Phase C prerequisite): ONLY parameters
        // carry across a cancellation point — a `let` before `yield;` is
        // undefined in later segments. This is what makes segmented-
        // continuation lowering exactly faithful (plan 2026-08-26-async-
        // phase-c §Reference).
        let program =
            parse_program("defn job(n: Int) -> Int { let acc: Int = n * 2; yield; term acc; };");
        let mut interp = Interpreter::new();
        interp.load_program(&program);
        let h = interp
            .eval_expr(&Expr::Spawn {
                type_name: "job".to_string(),
                args: vec![Expr::Decimal(5)],
                storage: crate::ast::SpawnStorage::Pooled,
            })
            .unwrap();
        interp.state.insert("t".to_string(), h);
        let v = interp.eval_expr(&Expr::Await(Box::new(Expr::Identifier("t".to_string()))));
        match v {
            Err(RuntimeError::UndefinedVariable { name }) => {
                assert_eq!(name, "acc", "the pre-yield local is gone");
            }
            Ok(x) => panic!("locals must NOT survive yield, got {:?}", x.as_i64()),
            Err(e) => panic!("unexpected error: {e}"),
        }
    }

    /// 2026-10-06 (BUGS.md "List<T> + List<T> silently miscompiles", Rule 5):
    /// the reference runs the SAME elaboration, so `a + b` on lists must yield
    /// the concatenated list here — and by Rule 5 the backend must agree. Before
    /// the fix the operator survived into codegen as integer `add` over two list
    /// handles and printed garbage while `check`/`build` both succeeded.
    #[test]
    fn list_plus_list_concatenates_in_the_reference_interpreter() {
        let (items, _universe) = crate::library::parse_and_check(
            "list_concat_interp.bv",
            r#"
import "std/collections.bv";
import "std/iterator.bv";
defn concat_demo() -> List<Int> {
    let a: List<Int> = [1, 2];
    let b: List<Int> = [3];
    term a + b;
};
"#,
        )
        .expect("List + List must typecheck and elaborate");
        let mut interp = Interpreter::new();
        interp.load_program(&items);
        let v = interp
            .call_function("concat_demo", &[])
            .expect("concat_demo must run");
        let Value::Product { fields, .. } = &v else {
            panic!("concat must return a list (product), got {v:?}");
        };
        let got: Vec<i64> = fields
            .iter()
            .map(|f| f.as_i64().expect("Int elements"))
            .collect();
        assert_eq!(got, vec![1, 2, 3], "[1,2] + [3] must concatenate");
    }
}

#[cfg(test)]
mod json_interpreter_tests {
    use super::*;

    fn interp_with(src: &str) -> Interpreter {
        let (items, _) =
            crate::library::parse_and_check("interp_json_test.bv", src).expect("must typecheck");
        let mut interp = Interpreter::new();
        interp.load_program(&items);
        interp
    }

    /// 2026-10-06 (BUGS.md "json.bv array parsing hangs in the interpreter"):
    /// the reference must parse arrays like the backend. Before the fix the
    /// txn `parse_array_elems` spun forever (its match-arm writes were discarded
    /// against a cloned binding map), `parse_value("1")` errored (eager `||`),
    /// and a defn without `term` returned the initial `Int(0)`.
    #[test]
    fn json_arrays_parse_in_the_reference_interpreter() {
        // 2026-12-12: json.bv's decoder calls `utf8_encode`, which lives in the
        // cast lane. The compiler's prelude supplies it; this harness builds its
        // own world from the import list, so the NATIVE lane is named here --
        // deliberately not in json.bv, which must stay lane-neutral.
        let mut interp = interp_with(
            "import \"std/cast_lanes.bv\";\nimport \"std/collections.bv\";\nimport \"std/iterator.bv\";\nimport \"std/json\";",
        );
        let s = Value::bits(b"[1,2,3]".to_vec());
        let Ok(Value::Sum { name, payload }) = interp.call_function("json_parse", &[s]) else {
            panic!("json_parse must return a Result");
        };
        assert_eq!(name, "Ok", "json_parse(\"[1,2,3]\") must succeed");
        let v = payload.first().cloned().unwrap();
        assert_eq!(
            interp
                .call_function("json_length", &[v.clone()])
                .unwrap()
                .as_i64(),
            Some(3),
            "[1,2,3] must parse to a 3-element array"
        );
        let first = interp
            .call_function("json_get_by_index", &[v, Value::int(0)])
            .unwrap();
        let Value::Sum { name, payload } = first else {
            panic!("json_get_by_index must return a Result");
        };
        assert_eq!(name, "Ok");
        let Value::Sum { name, payload } = &payload[0] else {
            panic!("element must be a JsonValue");
        };
        assert_eq!(name, "IntVal");
        assert_eq!(payload[0].as_i64(), Some(1));
    }

    /// 2026-10-06: `||`/`&&` SHORT-CIRCUIT — a guard must not read past the end
    /// when the left side already decides (contracts rely on it).
    #[test]
    fn boolean_operators_short_circuit_in_the_reference() {
        let mut interp = interp_with(
            "import \"std/char\";\n\
             defn safe(s: String, i: Int) -> Bool { term i >= CharCount#(s) || char_at(s, i) == ']'; };\n\
             defn safe_and(s: String, i: Int) -> Bool { term i < CharCount#(s) && char_at(s, i) == '1'; };",
        );
        let s = Value::bits(b"1".to_vec());
        assert_eq!(
            interp
                .call_function("safe", &[s.clone(), Value::int(1)])
                .unwrap()
                .as_bool(),
            Some(true),
            "i >= len must short-circuit before char_at(s, i)"
        );
        assert_eq!(
            interp
                .call_function("safe_and", &[s, Value::int(5)])
                .unwrap()
                .as_bool(),
            Some(false),
            "i < len false must short-circuit before char_at(s, i)"
        );
    }

    /// 2026-10-06: a defn's TRAILING EXPRESSION is its value when no `term`
    /// fires (json's `json_parse`/`json_length` have no `term`).
    #[test]
    fn trailing_expression_is_the_reference_result() {
        let mut interp = interp_with("defn tail(n: Int) -> Int { match n { 1 => 10, _ => 20 } };");
        assert_eq!(
            interp
                .call_function("tail", &[Value::int(1)])
                .unwrap()
                .as_i64(),
            Some(10)
        );
        assert_eq!(
            interp
                .call_function("tail", &[Value::int(2)])
                .unwrap()
                .as_i64(),
            Some(20)
        );
    }

    /// 2026-10-06: a match arm's writes reach the enclosing scope (the arm body
    /// is a Block of statements, not an isolated clone).
    #[test]
    fn match_arm_writes_reach_the_enclosing_scope() {
        let mut interp = interp_with(
            "defn arm(n: Int) -> Int { let acc: Int = 0; let _r = match n { 1 => { acc = 7; 0 } _ => 0 }; term acc; };",
        );
        assert_eq!(
            interp
                .call_function("arm", &[Value::int(1)])
                .unwrap()
                .as_i64(),
            Some(7)
        );
    }
}
