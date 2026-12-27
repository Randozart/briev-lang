// ── Backend Context Architecture ───────────────────────────────────────
//
// The counsel contract layer: inert identity attributes, checked by counsel-check.
use counsel::{post, pre};
//
// 2026-06-29: Three-tier context separation to eliminate the fragile
// "save/restore" anti-pattern that previously required manual cloning of
// 7+ fields at every inline txn boundary (see dispatch.rs emit_inline_txn_body).
//
// Why three contexts instead of one:
//   CompilerContext — global, read-only during codegen. Holds AST definitions,
//     target spec, FFI signatures, type info. Never modified once codegen starts.
//   FunctionContext — per-function, mutable. Holds SSA counter, local bindings,
//     phi state, arena slots. Cloned at inline boundaries; restored after.
//   BlockContext — per-basic-block, lightweight. Tracks current label and
//     transient allocations. Rarely needed beyond label tracking.
//
// Why not just make all per-function fields Clone-and-restore:
//   Cloning HashMaps at every inline boundary has measurable cost, but the
//   functional correctness benefit (eliminating state contamination) far
//   outweighs the overhead. If profiling shows this is a bottleneck, switch
//   to an arena-backed HashMap or an indexed slot approach.

use crate::analysis::FieldMode;
use crate::analysis::dependency_graph::DependencyGraph;
use crate::analysis::pgo::PgoProfile;
use crate::ast::{
    CellDef, EnumDefinition, Expr, ForeignSignature, Statement, TriggerDeclaration, Type,
};
use crate::backend::llvm::directive::OptimizationRemark;
use crate::backend::llvm::{AllocStrategy, ChimeraInfo};
use crate::target_spec::TargetSpec;
use crate::type_universe::TypeUniverse;
use std::collections::{HashMap, HashSet};

/// Compile-time contract for `--trace-reactor` / `--reactor-stall-ms`.
///
/// All values are baked into opted-in binaries. Default builds keep this
/// disabled and emit no trace declarations, globals, or tick-loop calls.
#[derive(Debug, Clone, Copy, Default)]
pub struct ReactorTraceConfig {
    pub enabled: bool,
    pub stall_ms: Option<u64>,
    pub stall_abort: bool,
}

impl ReactorTraceConfig {
    pub fn active(self) -> bool {
        self.enabled || self.stall_ms.is_some()
    }
}

// ── CompilerContext ───────────────────────────────────────────────────
//
// Global compilation context — immutable once code generation begins.
// Holds everything that does not change between functions/transactions.
// Previously part of the LlvmBackend god object; extracted to prevent
// accidental mutation during per-function codegen.

/// One registered `defer { ... }` body: the HIR lowering that emits natively
/// plus the SOURCE AST body to splice when a native child declines
/// (2026-11-12, H5 phase C — no statement reconstruction at flush time).
#[derive(Debug, Clone)]
pub struct DeferCleanupBody {
    pub hir: Vec<crate::hir::stmt::HirStmt>,
    pub ast: Vec<crate::ast::Statement>,
}

#[derive(Debug, Clone)]
pub struct CompilerContext {
    // Target & Spec
    pub spec: Option<TargetSpec>,
    pub explain: bool,
    pub dump_layout: bool,
    pub library_mode: bool,
    pub is_shared_lib: bool,
    /// 2026-07-23: Skip emitting the default main() entry point.
    /// Used by protocol bridge generators that provide their own main.
    pub no_main: bool,
    /// 2026-07-23: Emit C extension module init metadata (PyInit_*, etc.)
    pub module_init: bool,

    // State layout (built during generate(), then read-only)
    pub field_index_map: HashMap<String, usize>,
    pub field_types: Vec<String>,
    pub field_briev_types: Vec<Type>,
    pub field_initializers: HashMap<String, Option<Expr>>,
    /// 2026-08-11 (2b2 slice 2b): component-instance slot initializers from
    /// Briev-side seeds (`c1.count` → 5). build_field_index merges them into
    /// field_initializers after the StateDecl registration.
    pub component_initializers: HashMap<String, Expr>,
    pub field_modes: HashMap<String, FieldMode>,
    pub cache_slots: HashMap<String, HashMap<String, (usize, usize)>>,
    pub range_bounds: HashMap<String, (i64, i64)>,
    pub field_to_meta_idx: HashMap<String, usize>,
    /// 2026-08-01 (D2): garbage scheduling — txn name → heap-backed fields to
    /// free after that txn's body (the frontend-computed free_after map).
    pub global_free_after: HashMap<String, Vec<String>>,
    /// 2026-08-06 (fix): closures collected during emission, emitted as
    /// top-level functions at the end of the module.
    pub pending_closures: Vec<PendingClosure>,
    /// 2026-12-02 (#202 re-disposition): defn-name → fn-typed-param bridges —
    /// per-defn shim functions that adapt the boxed-i64 closure ABI to the
    /// defn's native ABI, queued during emission, emitted at module end.
    pub pending_defn_bridges: Vec<PendingDefnBridge>,
    /// 2026-08-04 (out-observability plan): names whose calls are liveness
    /// roots (`out defn`/`out node`/`out txn`) or whose reads/writes are live
    /// (`out`/`vol` lets). Frontend-computed into AnalysisResults; copied here
    /// so the backend's guard-outlining / folding gates treat calls to these
    /// like observable-intrinsic calls.
    pub observable_names: std::collections::HashSet<String>,
    /// 2026-08-15 (coll grow-on-full): (txn, coll_obj_type) pairs whose coll
    /// length provably stays below capacity across the txn — the grow guard is
    /// dead and is stripped from the inlined push member body. Frontend-driven
    /// (src/analysis/coll_length.rs).
    pub coll_safe_txns: std::collections::HashSet<(String, String)>,
    /// 2026-08-16 (three-track Phase 2): (txn, coll_name) -> intra-firing peak
    /// for LOCAL colls needing a pre-grow `EnsureCap#(q, peak)` at their
    /// construction (let site). Per coll NAME — two local `Q`s in one txn must
    /// not share a guard strip. Frontend-driven (src/analysis/coll_length.rs).
    pub coll_pregrow: std::collections::HashMap<(String, String), i64>,
    /// 2026-08-26 (async Phase C, plan 2026-08-26-async-phase-c-segmented-
    /// lowering.md): spawned defns' segment bodies + param types, computed
    /// once by the frontend pass and consumed by emit_task_runtime. Only
    /// spawn-targeted defns appear here.
    pub task_segments:
        std::collections::HashMap<String, (Vec<Vec<Statement>>, Vec<(String, Type)>)>,
    /// 2026-08-26 (async Phase D): per-obj port wiring order — base name →
    /// (in-port names, out-port names). Populated alongside struct_types so
    /// spawn can allocate/wire event-slot columns positionally.
    pub obj_port_wiring: std::collections::HashMap<String, (Vec<String>, Vec<String>)>,
    /// 2026-08-26 (async Phase D): port-event lowering is an LLVM-surface
    /// feature; the flag gates the emission arms. Always true on this
    /// backend (capability `obj_ports` mirrors it).
    pub obj_ports_enabled: bool,
    /// 2026-08-16 (multi-node internal fold, Direction 3): reactive txn names
    /// whose whole bounded pass runs inside `@txn_<name>` (a noinline countdown
    /// loop) — the reactor dispatch calls the txn once per pass instead of
    /// inlining the per-firing body.
    pub internal_fold_txns: std::collections::HashSet<String>,
    /// #278: native reactor tracing/stall instrumentation, opt-in only.
    pub reactor_trace: ReactorTraceConfig,
    /// #278: stable node id per reactive transaction for trace records.
    pub reactor_trace_node_ids: HashMap<String, super::reactor_trace::TraceWord>,
    /// #278: number of reactive nodes (trace runtime record count).
    pub reactor_trace_node_count: super::reactor_trace::TraceWord,
    /// #278: C-string globals interned only when tracing is active.
    pub reactor_trace_strings: Vec<String>,
    /// 2026-08-03: Per-export `needs_state` from the export ABI analysis
    /// (src/analysis/export_abi.rs). Pure exports keep a clean C ABI;
    /// exports that transitively reach machine state carry `ptr %state` first.
    pub export_needs_state: HashMap<String, bool>,
    /// 2026-09-23 (stateless-defn mechanism): per-callable `needs_state` for
    /// every regular defn and callable txn (not reactive nodes) from
    /// src/analysis/export_abi.rs. Drives emission: pure helpers and pure
    /// callable txns (cstr doors over Load#/Alloc#, arithmetic lanes) emit
    /// WITHOUT `ptr %state`, keeping GLUE exports on a clean C ABI.
    /// 2026-12-19 (#324): callable txns joined this map so a pure txn no
    /// longer forces a hidden state parameter into its callers.
    pub defn_needs_state: HashMap<String, bool>,
    /// 2026-10-20 (storage-class ABI): per-defn verdict for the derived
    /// PLAIN/plumbing context. Independent of `%state`; a defn may need both.
    pub defn_needs_plain: HashMap<String, bool>,
    /// 2026-10-21 (P2-1 ReturnedSmall): internal enum-returning defns whose
    /// return forms are constructor-shaped; they take a hidden ptr out slot.
    pub defn_sret: std::collections::HashSet<String>,
    /// 2026-10-30 (D4 caller destination): object-returning defns proven safe
    /// to write into a caller-owned hidden image.
    pub defn_object_sret: std::collections::HashSet<String>,
    /// 2026-10-21 (TCO-safe sret): tail-recursive defns whose sret call
    /// slots are hoisted to the non-recursive caller. Value = ordered hidden
    /// sret callee names; each becomes one `ptr` parameter.
    pub defn_hoisted_sret: HashMap<String, Vec<String>>,
    /// 2026-10-21 (TCO-safe sret): direct self-tail-recursive defns.
    pub tail_recursive: std::collections::HashSet<String>,
    /// 2026-10-23 (direct tail-loop lowering): defns lowered to an explicit
    /// loop instead of a recursive self-call.
    pub tail_loop: crate::analysis::tail_recursion::TailLoopPlan,
    /// Direct tail calls whose region restore would otherwise follow the call.
    pub barrier_loops: std::collections::BTreeSet<String>,
    /// 2026-11-16 (M2 tail-loop owned destruction): per-defn owned (String/
    /// List) loop-carried parameter slots the loop lowering must destroy, from
    /// the owned-storage pass. Also widens `tail_loop_enabled` to owned-carrying
    /// defns that the carrier-only gate used to exclude.
    pub owned_tail_params: crate::hir::owned_storage::OwnedTailLoopPlan,
    /// One-output iteration proofs indexed by entry-node name and statement position.
    pub(crate) overwrite_loops: crate::analysis::reclamation::overwrite_loop::Plan,
    /// 2026-12-05 (#223): the subset of the reclamation plan's
    /// `iteration_regions` that this compilation actually loop-lowered. Those
    /// defns enter/leave the region frame at the loop head/backedge; every
    /// other iteration candidate falls back to the ordinary region handling.
    pub iteration_regions: std::collections::BTreeSet<String>,
    /// 2026-12-05 (#223): iteration regions whose closure contains a
    /// barrier/grower (a closed region) — the loop lowering uses
    /// `__briev_region_enter_closed` for them.
    pub closed_iteration_regions: std::collections::BTreeSet<String>,
    /// 2026-10-21 (nested carrier slots): loop-carried inline nested enum
    /// ownership plan for direct self-tail-recursive defns.
    /// 2026-10-30 (D3b): semantic enum facts joined with physical layout.
    pub enum_lowering: crate::backend::llvm::enum_lowering::EnumLoweringPlan,
    /// 2026-10-30 (destination ownership D3): generalized frontend plan.
    /// Enum ABI decisions consume it first; later lanes read the same plan.
    pub generalized_destination_ownership:
        crate::analysis::destination_model::GeneralizedDestinationOwnershipPlan,
    /// D6 pipeline invariant: true only after `generate` attaches the
    /// destination-ownership analysis. Destination-dependent lowering must not
    /// invent fallback semantics when this is false.
    pub destination_plan_attached: bool,
    /// Precomputed owner/type pairs proven safe for a function-frame image.
    pub stack_object_types: std::collections::BTreeMap<String, std::collections::BTreeSet<String>>,
    /// Per-owner HIR tuple sites proven unreachable from frame-exit/external
    /// roots. The LLVM materializer consumes this directly; empty stays heap.
    pub tuple_placements: crate::hir::reclamation::TuplePlacementPlan,
    /// PE-4 W1: HIR-native frame-inheriting allocation facts consumed by the
    /// reclamation frame-placement pass.
    pub region_frames: crate::hir::reclamation::RegionFrameFacts,
    /// 2026-10-29 (enum value model groundwork): concrete value-class planner
    /// Copy#/Fill#/Volatile*/SysCall#), including through callees. Emitted
    /// with #13 (full memory(readwrite)) instead of the argmemonly #8 lie.
    /// A caller's attribute must be at least as permissive as its callees'
    /// effects — `print_str` reaches `SysCall#` via `write_all`; with #8
    /// (argmem-only) LLVM deleted every store that filled the write buffer.
    pub defn_touches_raw_memory: std::collections::HashSet<String>,
    /// Defns that may trap/halt directly or through a callee. Their calls are
    /// observable even when the result is unused and must not carry
    /// `willreturn`.
    pub defn_may_trap: std::collections::HashSet<String>,
    /// 2026-10-15 (type-dependent member statefulness): concrete type names
    /// with at least one state-taking member (export_abi::type_stateful_members).
    /// A monomorphized trait default/generic specialized to such a type must
    /// take `%state` even when the base (type-agnostic) verdict is stateless —
    /// `put_cstr$GrowBuf` reaches `Malloc#` through `GrowBuf.put_u8`, while
    /// `put_cstr$ByteBuf` does not. Consumed at the specialization site
    /// (emit_expr.rs) to OR into the mono copy's `defn_needs_state`.
    pub type_stateful_members: HashSet<String>,
    /// 2026-07-27: Reverse index from state field position to field name.
    /// Used by load_field_type() to look up !range metadata by field index.
    pub idx_to_field_name: HashMap<usize, String>,
    // 2026-07-04: Metadata ID for the !StateAliasScope used by !noalias
    // on Ptr<T> volatile accesses. Set during IR emission, then read-only
    // by intrinsics.rs volatile_load#/volatile_store# emission.
    pub state_alias_scope_md: usize,
    /// 2026-10-22: LLVM metadata IDs and definitions belong to the module.
    /// Fixed reservations overlapped on large type universes; function resets
    /// also dropped pending nodes. All non-TBAA nodes share this allocator.
    pub metadata_counter: usize,
    pub pending_metadata: String,
    pub exit_condition: Option<Box<Expr>>,
    pub has_natural_exit: bool,
    /// 2026-08-11 (view wiring): state fields referenced by the web view's
    /// bindings (`b-text`, `b-show`, `b-each`, …). The DOM consumes them, so
    /// they are live by the observability-as-liveness rule and must never be
    /// pruned by dead-field elimination. Frontend-computed (ViewCompiler
    /// root signals) and copied here before generate().
    pub view_bound_fields: std::collections::HashSet<String>,
    /// 2026-10-17 (plain storage, SPEC §8.1): top-level lets classified
    /// PLAIN — declared `plain`, or bare and unreferenced by the proof
    /// surface (contracts, watchdogs, `#!exit`, `endprogram` output, view
    /// bindings). Lowered to module-scope `@name` globals, NOT `%State`
    /// fields: defns touching only plain lets carry no `%state`, so the
    /// state alloca never escapes through them (the buffered-stdout
    /// regression). Computed in generate_with_analysis before build_field_
    /// index; the classification's check (declared-vs-inferred) fires there.
    pub plain_lets: std::collections::HashSet<String>,
    /// Plain-let lowering table: type + initializer expr for module-scope
    /// `@name = global <ty> 0` emission and (when the init is non-trivial)
    /// pre-reactor seeding beside the `init` invariants.
    pub plain_global_types:
        std::collections::HashMap<String, (crate::ast::Type, Option<crate::ast::Expr>)>,
    /// 2026-10-21 (plain-context experiment): deterministic field order for
    /// the stack `%PlainState` aggregate. Empty unless a plain-context
    /// experiment is active.
    pub plain_index_map: std::collections::HashMap<String, usize>,
    /// 2026-10-17 (readiness gate 1): async-dispatched nodes' watchdog specs
    /// for emit_async_phase's gate (name, spec) — populated from the txn list
    /// right before main emission; the phase needs &mut self, so the contracts
    /// ride in ctx.
    pub async_phase_watchdogs: Vec<(String, Option<crate::ast::top::WatchdogSpec>)>,
    /// 2026-08-12 (Iterable protocol, slice 4): the `b-each` iterable fields
    /// that are generic collections — the backend emits a
    /// `__view_items_<field>()` snapshot materializer for each (driving the
    /// collection's op Count/op At into a `[len][word…]` buffer the shim reads).
    pub collection_iterables: std::collections::HashSet<String>,
    /// 2026-08-12 (slice 4): whether `@reactor_tick` was emitted — a folded
    /// program (no live reactive nodes) omits it, so `render_frame` must not
    /// call it (an undefined `@reactor_tick` fails llc).
    pub has_reactor_tick: bool,
    /// 2026-09-01 (Track B): the whole program's accel kernels may use the
    /// resident launch path (all-readers-are-kernels proven per field).
    pub accel_resident_ok: bool,
    /// 2026-09-02: Minimum work-item count for GPU dispatch (--accel-cpu-fallback).
    /// Shapes with fewer work items fall to the CPU loop instead.
    pub accel_cpu_fallback: Option<u64>,

    // MMIO & Schema
    pub mmio_fields: HashMap<String, u64>,
    pub mmio_initializers: HashMap<String, Option<Expr>>,
    pub mmio_prepopulated: bool,
    /// 2026-07-26: Replaced DbrievType with HashSet. The type annotation
    /// was never read in production — only names matter for cross-validation.
    pub schema_alias_names: HashSet<String>,

    // FFI & Declarations
    pub triggers: HashMap<String, TriggerDeclaration>,

    /// 2026-08-27 (cbv-HW plan Slice B): @-addressed trigger VALUE reads —
    /// name -> static address. Reads lower to a volatile load through the
    /// boxed-pointer ABI (inttoptr of the constant). Writes are rejected by
    /// the typechecker (pins are inputs).
    pub trg_addresses: HashMap<String, u64>,
    pub trigger_names: Vec<String>,
    pub frgn_map: HashMap<String, ForeignSignature>,
    pub defn_params: HashMap<String, Vec<Type>>,
    pub defn_return_types: HashMap<String, Vec<Type>>,
    /// 2026-10-13 (static trait-constrained generics, SPEC §8.6, S6): the AST
    /// of every GENERIC top-level defn (type_params non-empty), keyed by name.
    /// A generic defn is emitted ONCE type-erased today; for a trait-bounded
    /// param the body's trait call dangles. The backend monomorphizes per
    /// concrete instantiation at the call site, reading the body/params from
    /// here, substituting the type params, and emitting a specialized symbol.
    pub generic_defns: HashMap<String, crate::ast::top::Definition>,
    /// 2026-11-05 (H3.6): base HIR callables for generic defns, keyed by base
    /// name. Populated by default since the 2026-11-09 flip (`BRIEV_HIR_EMIT=0` opts out); the specialization site
    /// substitutes via `hir::specialize` and feeds the statement seam.
    pub generic_hir: HashMap<String, crate::hir::HirCallable>,
    /// 2026-10-13 (S6): type-param names per generic defn (`bump_twice` →
    /// ["T"]), the substitution key order for mangling + param substitution.
    pub generic_defn_type_params: HashMap<String, Vec<String>>,
    /// 2026-10-13 (S6): pending specializations to emit after the main defn
    /// loop — (mangled symbol, base defn name, type-param → concrete subst).
    /// Enqueued at a call site when a new instantiation is first seen.
    pub pending_defn_specializations: Vec<(String, String, HashMap<String, Type>)>,
    /// 2026-10-13 (S6): mangled symbols already enqueued/emitted — dedups the
    /// worklist so one instantiation is emitted once.
    pub emitted_defn_specializations: std::collections::HashSet<String>,
    /// 2026-09-13 (defn-liveness emission): the frontend-computed set of
    /// call-reachable defn/txn names. The Definitions/callable-txn emission
    /// gates SKIP anything outside it (`emit_all_defns` overrides —
    /// `--keep-all-defns` diagnostics). defn_params registration above stays
    /// ALL-defns: calling-convention checks and declare-skip logic must keep
    /// seeing the full imported surface. See docs/architecture/defn-liveness.md.
    pub live_defns: std::collections::HashSet<String>,
    pub emit_all_defns: bool,
    /// 2026-09-13: explicit override (`--keep-all-defns` diagnostic flag /
    /// emission-shape test opt-in). Unlike the library-mode implication, this
    /// survives generate()'s analysis-driven recompute.
    pub force_emit_all: bool,

    // Constants & Strings
    pub string_constants: Vec<String>,
    /// 2026-08-06 (Phase 7): raw-bytes Data literals (`#b"..."`) — emitted as
    /// `@bstr.N` globals carrying the exact bytes (`\xHH`), distinct from the
    /// lossy UTF-8 string constants.
    pub byte_constants: Vec<Vec<u8>>,
    /// 2026-08-07 (object instance pools): `@bmask.N` globals — raw i8 arrays (0/1) built
    /// from compile-time Boolean mask literals in `data[mask]`.
    pub mask_constants: Vec<Vec<u8>>,
    /// 2026-08-07 (object instance pools): the prefixed member slots of
    /// unpacked obj instances (`st.data`, `st.len`). They are ALWAYS live —
    /// the field-liveness scan does not yet walk member bodies, so without
    /// this an unpacked member referenced only inside a member txn would be
    /// pruned as Never.
    pub instance_slots: std::collections::HashSet<String>,
    /// 2026-08-07 (object instance pools): unpacked obj instance name → (obj
    /// base, its Init expression) — `let b: Box<Int, 5> = 0` → ("Box", 0).
    /// The Init member runs against the instance's prefixed slots during
    /// init_state.
    pub obj_instance_inits: std::collections::HashMap<String, (String, Expr)>,
    /// 2026-10-20 (obj-globals): pooled-instance row assignment. Every
    /// top-level instance gets its OWN row in its base's pool columns
    /// (previously all static instances shared row "0" and aliased).
    pub instance_rows: std::collections::HashMap<String, String>,
    /// Number of top-level (static) instances per pool base — sizes the
    /// columns and sets where spawn allocation starts.
    pub static_instance_counts: std::collections::HashMap<String, usize>,
    pub constants: HashMap<String, (Type, Expr)>,
    /// 2026-10-03 (const-expression folding, LLVM parity with the GPU
    /// readers — plan `2026-10-03-declared-dot-detect-reduction-rung.md`):
    /// the program's const VALUES in declaration order, each init folded
    /// against the consts before it (`const MN: Int = M * N;` resolves).
    /// Populated alongside `constants`; read by the state-decl dim
    /// resolution (`vector_array_llvm_type`).
    pub const_values: HashMap<String, i64>,
    /// 2026-09-06 (Phase 8): the section(".name") placement per constant
    /// (the parser carries it on the Constant item; the @constant global
    /// emission reads it).
    pub constant_sections: HashMap<String, String>,
    /// 2026-08-09 (init kind, Phase 2): runtime-seeded invariants, name → type
    /// + seeding form. Emitted as mutable globals (`@name = global ... 0`),
    /// seeded once in the pre-reactor phase (emit_init_state /
    /// emit_inline_init_stores / __briev_init_state), then read via load. Not
    /// folded like `constants` — the value is only known at runtime.
    pub inits: HashMap<String, crate::ast::top::InitDecl>,

    // Type info
    pub struct_types: HashMap<String, Vec<(String, Type)>>,
    /// 2026-08-13 (layout-keywords plan): `pack struct` names. Carried on the
    /// context (frontend-declared), NOT on ResolvedType — the type still owns
    /// only protocol + declared metadata; codegen consults the packed layout
    /// helper when it must materialize the representation.
    pub packed_structs: HashSet<String>,
    /// 2026-08-15 (coll plan): `coll obj`/`coll struct` storage modes — the
    /// compiler picks the most effective representation per shape (SPEC §8.10,
    /// "storage is the compiler's choice"). `seq coll` forces the contiguous
    /// element block.
    pub coll_storage: HashMap<String, crate::backend::llvm::coll_scaffold::CollStorage>,
    /// 2026-08-13 (layout-keywords plan Phase 5): atomic field slots, keyed
    /// `"<type>.<field>"` → ordering ("seq", "relaxed", "acquire", "release",
    /// "bartered"). Populated at registration from the parser's
    /// metadata["atomic_fields"] carrier; field load/store emitters query
    /// membership and ordering to emit `load atomic`/`store atomic` (SPEC §8.2).
    pub atomic_fields: std::collections::HashMap<String, String>,
    /// 2026-08-13 (layout-keywords plan Phase 6): `union` type names — all
    /// fields overlay at offset 0; the type materializes as a byte array of
    /// the largest aligned field storage (SPEC §8.2).
    pub unions: HashSet<String>,
    /// 2026-08-13 (obj value ABI): `obj` declaration names whose VALUES are
    /// boxed i64 (or i{int_bits}) handles — the pooled-instance representation
    /// used by state slots, struct literals, and field access. Distinct from
    /// `struct_types`, which also holds StaticStruct (C-compatible) names that
    /// are REAL pointers at the FFI boundary. `llvm_type`/params/returns use
    /// the handle width for obj types so a defn returning an obj (new_builder)
    /// and one taking it (append_char) share one representation.
    pub obj_types: std::collections::HashSet<String>,
    /// 2026-07-31 (A8): obj member declarations (txn/defn/node bodies), keyed
    /// by type name. Used by MethodCall codegen to emit the member body with
    /// `self` bound to the receiver instance.
    pub obj_members: HashMap<String, Vec<crate::ast::TopLevel>>,
    /// 2026-10-08 (stabilise-for-use T1, Phase 5c): trait requirement slot
    /// order — trait name → the ordered member names (defn/txn/op order, as
    /// declared in the trait). A `dyn <Trait>` member call loads the thunk
    /// table slot at the requirement's index. Sorted at iteration (Rule:
    /// deterministic IR).
    pub dyn_trait_slots: HashMap<String, Vec<String>>,
    /// 2026-10-08 (T1): the concrete types that appear in a `dyn` coercion in
    /// this program — trait name → set of concrete type names (from
    /// `let x: dyn Trait = Concrete { .. }` sites). Only these (trait,
    /// concrete) pairs get a thunk table emitted.
    pub dyn_concrete_pairs: HashMap<String, std::collections::BTreeSet<String>>,
    /// 2026-10-08 (T1): the impl `defn` bodies, keyed by `"<concrete>::<slot>"`
    /// — the `Definition` from the `impl <concrete> { defn <slot> ... }` block.
    /// Populated once during register_dyn_thunks; emitted as thunk fns at
    /// module end by emit_dyn_thunk_fn (no repeated AST scan per thunk).
    pub dyn_impl_bodies: HashMap<String, crate::ast::Definition>,
    /// 2026-10-09 (dyn derive-don't-fix, Phase B): the impl `defn` bodies as
    /// `TopLevel::Definition`, keyed by `"<concrete>::<slot>"` — the same key as
    /// dyn_impl_bodies. Stored as a TopLevel so emit_member_body (the A5
    /// self-bound member emission) can inline the impl body directly for the
    /// INLINE dispatch form (the concrete is provable at the use-site, so the
    /// `dyn` is erased and the body inlined — no vtable, no tag, no payload
    /// move). Distinct from dyn_impl_bodies (the raw Definition) only in the
    /// wrapper so emit_member_body's match arm can consume it.
    pub dyn_impl_member: HashMap<String, crate::ast::TopLevel>,
    /// 2026-10-08 (T1): the concrete type of each `dyn`-typed binding, keyed by
    /// binding name. Recorded at the coercion site (`let g: dyn Trait =
    /// Concrete { .. }`) so a later `g.member()` member call can recover which
    /// concrete's thunk table to load (the A5 rule re-types the binding to
    /// `dyn Trait`, erasing the concrete from let_original_types).
    pub dyn_concrete_of: HashMap<String, String>,
    /// 2026-10-09 (dyn identity-in-value, Phase B follow-up): the concrete
    /// TAG of each `dyn`-typed binding, keyed by binding name. The tag is a
    /// small per-trait concrete index (the identity of the concrete) that
    /// RIDES IN THE VALUE — it survives a `dyn` flowing through a `defn`
    /// return, a call argument, a field store, or a phi (the name-keyed
    /// `dyn_concrete_of` does not). At the use-site, the tag selects the
    /// dispatch form: a compile-time-constant tag → Inline (erase the dyn); a
    /// small known set of tags → Switch (a `switch` on the tag, each arm
    /// inlines its impl body); an open set → Vtable (the fallback). See
    /// docs/plans/2026-10-09-dyn-identity-in-value.md.
    pub dyn_concrete_tag_of: HashMap<String, i64>,
    /// 2026-10-12 (SPEC §8.6.1 Option B, plan 2026-10-11-coll-element-size.md):
    /// per-`Collection<dyn Trait>`-binding concrete sets + the dispatch form
    /// (§8.6.1 Inline/Switch/Vtable) each element-read site is licensed to
    /// use. Computed ONCE in the frontend (dyn_concrete_sets pass, mirroring
    /// the interpreter's reference resolution) and read here — the backend
    /// consumes the decision, never re-derives (frontend-driven-dispatch).
    /// Keyed by the COLLECTION BINDING name (`handlers`), not the trait: the
    /// set is per-collection, not the global per-trait conformance set
    /// (`dyn_concrete_pairs`).
    pub dyn_collection_info:
        std::collections::HashMap<String, crate::analysis::dyn_concrete_sets::DynCollectionInfo>,
    /// 2026-07-31 (A8): obj declared type-parameter names, keyed by type name
    /// (`obj Stack<T, N>` → ["T", "N"]). Used to substitute a receiver's
    /// concrete type args into the generic slots/members (monomorphization).
    pub obj_type_params: HashMap<String, Vec<String>>,

    pub cell_defs: HashMap<String, CellDef>,
    pub cell_state_types: HashMap<String, (HashMap<String, usize>, Vec<String>)>,
    pub cell_wires: Vec<(String, String, String, String)>,
    pub cell_trigger_bindings: Vec<(String, String, String)>,

    /// 2026-08-23 (Phase 5d): variant constructor registry from TypeDef
    /// enums — variant name → (enum name, tag index). Built during the
    /// definition walk; read by construction calls + match dispatch.
    // Optimization
    pub optimize_budget: u64,
    /// 2026-07-22: Initial arena buffer size in bytes. Default 65536 (64KB).
    /// Larger values reduce realloc calls; smaller values waste less memory.
    pub arena_initial_size: u64,
    /// 2026-07-18: Max stack allocation size. Allocs above this → heap.
    pub stack_threshold: u64,
    pub optimize_report: bool,
    pub optimize_size: Option<u64>,
    pub pgo_profile: Option<PgoProfile>,
    pub dead_info_disabled: bool,
    pub emit_remarks: bool,
    pub has_cycles: bool,
    /// 2026-07-27: Byte size of the %State struct. Computed after field index
    /// population in generate(), used as dereferenceable(N) on ptr %state params.
    pub state_size_bytes: u64,
    /// 2026-07-28: Transition graph from analysis pipeline — carries bounded_pre
    /// (induction variable, bound, direction) and increments per transaction name.
    /// Used by emit_toplevel.rs for precise !prof branch weights on guard conditions.
    pub transition_graph: Option<crate::analysis::transition_graph::ReactorTransitionGraph>,
    /// 2026-11-16 (per-worker arena plan, Stage 2a): the gate-validated
    /// `on thread <N>` plan. Pinned programs emit one tick per worker;
    /// unpinned programs (`worker_count == 0`) keep the ordinary single-worker
    /// dispatch, byte-identical to before this field existed.
    pub thread_plan: crate::analysis::thread_plan::ThreadPlan,
    /// Possible state writes at browser commit boundaries, including helper
    /// calls. Frontend-computed; the web flush batch consumes it.
    pub web_commit_writes: std::collections::HashMap<String, std::collections::HashSet<String>>,
    /// 2026-08-07 (object instance pools): the proven maximum live instances
    /// per obj base — the member column sizes (predictably inexhaustible).
    pub spawn_pools: std::collections::HashMap<String, usize>,
    /// 2026-08-07 (object instance pools): the runtime-bound spawn terms per
    /// obj base — the columns of a base here are RUNTIME-SIZED heap buffers
    /// (malloc'd at init to the sum of the terms + 1, SPEC §16.6 dependent
    /// bounds). Keys that also appear in `spawn_pools` still include the
    /// static capacity as a minimum (rows = static_cap + sum(terms)).
    pub dependent_pools:
        std::collections::HashMap<String, Vec<crate::analysis::spawn_pool::DependentTerm>>,
    /// 2026-08-09 (Phase 5): storage class of non-pooled spawn bases — `box`
    /// (per-instance-heap) or `spill` (growable). Bases here never get a
    /// static `[capacity x T]` column; their spawns allocate per instance.
    pub spawn_storage: std::collections::HashMap<String, crate::ast::SpawnStorage>,
    /// 2026-08-09 (Phase 5): per-instance-heap (box/spill) member layout — base
    /// → member → (byte offset within the instance block, Briev type). The boxed
    /// block is one instance's worth of member storage laid out like the static
    /// instance columns; member access inttoptrs the handle + GEPs the offset.
    pub boxed_offsets: std::collections::HashMap<
        String,
        std::collections::HashMap<String, (u64, crate::ast::Type)>,
    >,
    /// 2026-08-07 (object instance pools): state-field indices whose column is
    /// a DEPENDENT heap buffer → the LLVM element type string of one row (the
    /// static column's `load_ty`). Member access GEPs through the buffer
    /// pointer stored in the slot.
    pub heap_columns: std::collections::HashMap<usize, String>,
    /// 2026-07-31: Phase 2 measurement passes (plan §7) — set once in
    /// generate() from AnalysisResults so emission consumers read frontend
    /// analysis instead of re-walking bodies. See §7.5.
    /// `density` per reactive txn (the `#11 → #0` downgrade),
    /// `inline_decisions` per callable txn (auto-inline), and the program-wide
    /// `modulo_partition` (modulo-switch dispatch).
    pub density: HashMap<String, crate::analysis::density::ComputeDensity>,
    pub inline_decisions: HashMap<String, crate::analysis::inline_cost::InlineDecision>,
    /// 2026-10-16 (cpp-vs-briev P2, flaw 2): reactive node-txn auto-inline
    /// decision (weighted cost) — the alwaysinline fallback consumes it.
    pub node_inline_decisions: HashMap<String, crate::analysis::inline_cost::InlineDecision>,
    pub modulo_partition: Option<crate::analysis::modulo_partition::ModuloPartition>,
    /// 2026-07-28: Per-transaction iteration bounds from RegionAnalyzer.
    /// Maps txn_name → iteration_count. Used with bounded_pre + increments for !prof.
    pub iter_bounds: HashMap<String, u64>,
    /// 2026-07-27: Pre-computed parameter string for `ptr %state` with noundef
    /// and conditional dereferenceable(N). Set by set_state_ptr_param().
    pub state_ptr_param: String,
    /// 2026-07-27: Set of function names proven to need arena initialization.
    /// Populated pre-codegen by analyze_arena_need. When empty for a given
    /// function, arena fields in %State and emit_arena_init/fini are skipped.
    pub needs_arena: HashSet<String>,

    // 2026-07-26: Native integer width for Int protocol (default 64).
    // Controls i32 vs i64 emission for Int/UInt types.
    // WASM targets set to 32 to avoid BigInt in JavaScript.
    pub int_bits: u64,

    // Target triple config (Phase 6 — WASM support)
    /// LLVM target triple (e.g. "x86_64-unknown-linux-gnu", "wasm32-unknown-wasi").
    /// 2026-07-11: Phase 6 — read by emit_header() for dynamic target configuration.
    pub target_triple: String,
    /// LLVM data layout string. None = use default for target triple.
    /// 2026-07-11: Phase 6.
    pub data_layout: Option<String>,

    // Embedded mode
    pub is_embedded: bool,
    /// 2026-09-13 (rv64 capability kernel): optional linker script path.
    /// When set, the backend emits `; linker: <path>` in the IR so compile.rs
    /// can pass `-T<path>` to the linker driver.
    pub linker_script: Option<String>,
    /// 2026-09-06 (ISR plan): the active target profile's ISR mechanism —
    /// the configured default for mechanism-less `isr` declarations.
    pub isr_mechanism: Option<String>,
    /// 2026-09-06 (ISR plan): true when the program declares ISR handlers —
    /// state becomes a GLOBAL (`@__briev_state`) so ISR bodies (which run
    /// on the hardware stack, outside main's frame) can share it with the
    /// reactor. Every `%state = alloca` site aliases the global via a
    /// zero-GEP instead.
    pub state_is_global: bool,
    pub type_universe: Option<TypeUniverse>,

    // Operator definitions (extracted from AST TypeDef bodies)
    /// 2026-07-20: Operator definitions per type, used by <- operator dispatch.
    /// Populated from TopLevel::TypeDef.body.operators in compile.rs before
    /// backend.generate(). Empty HashMap means all ops are backend-intrinsics.
    pub operator_defs: HashMap<String, Vec<crate::ast::top::OperatorDef>>,

    // 2026-07-30: Protocol casting graph — replaces operator_defs-based cast dispatch.
    // Every base protocol has a hardcoded direct lane to every other base protocol.
    // Variant edges from proto declarations add BFS-discoverable alternative paths.
    // See docs/plans/2026-07-30-casting-graph-rewrite.md and src/casting/graph.rs.
    pub casting_graph: Option<crate::casting::graph::CastingGraph>,

    // Dependency graph (built during generate(), then read-only)
    pub dep_graph: DependencyGraph,

    // 2026-07-26: Webstack (WASM-first rendering) enabled.
    // When true, emit __web_flush_state calls at term; and export
    // state_layout() for the JS shim. Only active for .rbv compilation
    // with BackendKind::Webstack.
    pub webstack_enabled: bool,
    /// The DOM runtime supplies a frame clock. Standalone wasm32 output
    /// keeps its own main loop even when web exports are enabled.
    pub browser_frames: bool,

    /// 2026-08-10: Size of the webstack flush buffer — the largest transaction
    /// write_set. Computed once in generate() from the transition graph (never
    /// re-walked), then read by both the term-site batch emitters and the
    /// @__web_flush_buf declaration. 0 before generate() runs.
    pub web_max_entries: u32,

    // 2026-07-28: Phase H.0 — consumer-metadata (`attr`) registry for hints.
    // Maps (key, value) metadata pairs to backend-specific LLVM IR attributes.
    // Loaded once from config/meta-vocab.dbv at CompilerContext construction.
    // Each backend has its own registry instance (Webstack/CIRCT load separately).
    pub metadata_registry: crate::backend::metadata::MetadataRegistry,
    /// 2026-12-17 (issue #301): frontend proof for `parallel` foreach loops;
    /// the emitter consumes it to attach LLVM access groups and loop metadata.
    pub parallel_loops: crate::analysis::parallel_loop::ParallelLoopAnalysis,
}

impl CompilerContext {
    /// Does this callable take the derived plain/plumbing context pointer?
    /// Separate from `defn_takes_state`: the two memory domains are orthogonal.
    /// Callable txns never take `%plain`, so only defns are in this map.
    pub fn defn_takes_plain(&self, name: &str) -> bool {
        self.defn_needs_plain.get(name).copied().unwrap_or(false)
    }

    /// 2026-09-23 (stateless-defn mechanism): does calling `name` require
    /// passing `%state`? A Briev defn or callable txn takes the state pointer
    /// iff its body/contract transitively needs state
    /// (compute_defn_needs_state). This replaces the blanket
    /// `defn_params.contains_key(name)` at every call-site gate — pure
    /// callables are emitted WITHOUT `%state` and must be called without it.
    /// 2026-12-19 (#324): callable txns share this same decision.
    pub fn defn_takes_state(&self, name: &str) -> bool {
        self.defn_params.contains_key(name)
            && self.defn_needs_state.get(name).copied().unwrap_or(true)
    }
    /// The hidden leading state argument for a call to `name`, as IR text.
    ///
    /// A STATE-TAKING definition is emitted with a leading `ptr %state`
    /// parameter; a stateless one is not. Every call site must ask, because
    /// getting it wrong passes an extra argument that the callee never declared —
    /// and the ABI happily accepts it, so the callee reads the state pointer
    /// where it expected the payload. This existed as an inline `if` in
    /// `emit_expr` while `emit_toplevel` hardcoded the state form, which is how
    /// `@briev_event_alloc_impl(ptr %state, i64 …)` came to call a one-parameter
    /// definition (caught by `ir_verify::mismatched_call_signatures`).
    pub fn state_prefix(&self, name: &str) -> &'static str {
        if self.defn_takes_state(name) {
            "ptr %state, "
        } else {
            ""
        }
    }

    /// 2026-07-29: Derive target float register count from LLVM target triple.
    /// Returns `usize::MAX` for virtual-register targets (WASM).
    /// See docs/plans/2026-07-29-phi-register-pressure-capping.md.
    pub fn float_register_count(&self) -> usize {
        // 2026-07-31: Phase 3 (§8.1) — the register budget comes from
        // config/targets.dbvl `[target.<triple-prefix>]`, replacing the
        // hardcoded triple-prefix match. Unknown targets fall back to the
        // x86_64 default and generate() warns (no silent x86 assumptions).
        crate::config_tuning::target_settings_for(&self.target_triple).float_registers
    }

    /// 2026-07-27: Parse the default pointer width (in bits) from a target data
    /// layout string. Looks for `-p:<abi>:<pref>-` (unqualified) or the largest
    /// `-p<num>:<abi>:<pref>-` (qualified address space). Falls back to 64.
    pub fn parse_pointer_width(dl: &str) -> u64 {
        // Match unqualified: -p:32:32- or -p:64:64-
        if let Some(cap) = dl.split('-').find_map(|seg| {
            let seg = seg.trim();
            if seg.starts_with("p:") {
                seg.split(':').nth(1).and_then(|s| s.parse::<u64>().ok())
            } else {
                None
            }
        }) {
            return cap;
        }
        // Fallback: find qualified p<num>:<abi>:<pref>, take largest abi
        let mut max_abi = 64u64;
        for seg in dl.split('-') {
            let seg = seg.trim();
            if let Some(rest) = seg.strip_prefix('p') {
                if let Some(abi) = rest.split(':').nth(1).and_then(|s| s.parse::<u64>().ok()) {
                    if abi > max_abi {
                        max_abi = abi;
                    }
                }
            }
        }
        max_abi
    }

    /// Get the pointer width in bytes for the current target.
    /// Derived from int_bits (set by data layout or CLI override).
    /// Pointer width in bytes = int_bits / 8.  The postcondition (term >= 0) is
    /// provable because u64 division never produces a negative value.
    #[post(term >= 0)]
    pub fn pointer_bytes(&self) -> u64 {
        self.int_bits / 8
    }

    pub fn new() -> Self {
        CompilerContext {
            spec: None,
            explain: false,
            dump_layout: false,
            library_mode: false,
            is_shared_lib: false,
            no_main: false,
            module_init: false,
            field_index_map: HashMap::new(),
            field_types: Vec::new(),
            field_briev_types: Vec::new(),
            field_initializers: HashMap::new(),
            component_initializers: HashMap::new(),
            field_modes: HashMap::new(),
            cache_slots: HashMap::new(),
            range_bounds: HashMap::new(),
            field_to_meta_idx: HashMap::new(),
            global_free_after: HashMap::new(),
            pending_closures: Vec::new(),
            pending_defn_bridges: Vec::new(),
            observable_names: std::collections::HashSet::new(),
            coll_safe_txns: std::collections::HashSet::new(),
            coll_pregrow: std::collections::HashMap::new(),
            task_segments: std::collections::HashMap::new(),
            obj_port_wiring: std::collections::HashMap::new(),
            obj_ports_enabled: true,
            internal_fold_txns: std::collections::HashSet::new(),
            reactor_trace: ReactorTraceConfig::default(),
            reactor_trace_node_ids: HashMap::new(),
            reactor_trace_node_count: 0,
            reactor_trace_strings: Vec::new(),
            export_needs_state: HashMap::new(),
            defn_needs_state: HashMap::new(),
            defn_needs_plain: HashMap::new(),
            defn_sret: std::collections::HashSet::new(),
            defn_object_sret: std::collections::HashSet::new(),
            defn_hoisted_sret: HashMap::new(),
            tail_recursive: std::collections::HashSet::new(),
            tail_loop: crate::analysis::tail_recursion::TailLoopPlan::default(),
            owned_tail_params: crate::hir::owned_storage::OwnedTailLoopPlan::new(),
            overwrite_loops: Default::default(),
            barrier_loops: std::collections::BTreeSet::new(),
            iteration_regions: std::collections::BTreeSet::new(),
            closed_iteration_regions: std::collections::BTreeSet::new(),
            enum_lowering: crate::backend::llvm::enum_lowering::EnumLoweringPlan::default(),
            generalized_destination_ownership:
                crate::analysis::destination_model::GeneralizedDestinationOwnershipPlan::default(),
            destination_plan_attached: false,
            stack_object_types: std::collections::BTreeMap::new(),
            tuple_placements: crate::hir::reclamation::TuplePlacementPlan::default(),
            region_frames: crate::hir::reclamation::RegionFrameFacts::default(),
            defn_touches_raw_memory: std::collections::HashSet::new(),
            defn_may_trap: std::collections::HashSet::new(),
            type_stateful_members: HashSet::new(),
            idx_to_field_name: HashMap::new(),
            collection_iterables: std::collections::HashSet::new(),
            has_reactor_tick: false,
            accel_resident_ok: false,
            accel_cpu_fallback: None,
            state_alias_scope_md: 0,
            metadata_counter: 0,
            pending_metadata: String::new(),
            exit_condition: None,
            has_natural_exit: false,
            view_bound_fields: std::collections::HashSet::new(),
            plain_lets: std::collections::HashSet::new(),
            plain_global_types: std::collections::HashMap::new(),
            plain_index_map: std::collections::HashMap::new(),
            async_phase_watchdogs: Vec::new(),
            mmio_fields: HashMap::new(),
            mmio_initializers: HashMap::new(),
            mmio_prepopulated: false,
            schema_alias_names: HashSet::new(),
            triggers: HashMap::new(),
            trg_addresses: HashMap::new(),
            trigger_names: Vec::new(),
            frgn_map: HashMap::new(),
            defn_params: HashMap::new(),
            defn_return_types: HashMap::new(),
            generic_defns: HashMap::new(),
            generic_hir: HashMap::new(),
            generic_defn_type_params: HashMap::new(),
            pending_defn_specializations: Vec::new(),
            emitted_defn_specializations: std::collections::HashSet::new(),
            live_defns: std::collections::HashSet::new(),
            emit_all_defns: false,
            force_emit_all: false,
            string_constants: Vec::new(),
            byte_constants: Vec::new(),
            mask_constants: Vec::new(),
            instance_slots: std::collections::HashSet::new(),
            obj_instance_inits: std::collections::HashMap::new(),
            instance_rows: std::collections::HashMap::new(),
            static_instance_counts: std::collections::HashMap::new(),
            constants: HashMap::new(),
            const_values: HashMap::new(),
            constant_sections: HashMap::new(),
            inits: HashMap::new(),
            struct_types: HashMap::new(),
            packed_structs: HashSet::new(),
            coll_storage: HashMap::new(),
            atomic_fields: std::collections::HashMap::new(),
            unions: HashSet::new(),
            obj_types: std::collections::HashSet::new(),
            obj_members: HashMap::new(),
            dyn_trait_slots: HashMap::new(),
            dyn_concrete_pairs: HashMap::new(),
            dyn_impl_bodies: HashMap::new(),
            dyn_impl_member: HashMap::new(),
            dyn_concrete_of: HashMap::new(),
            dyn_concrete_tag_of: HashMap::new(),
            dyn_collection_info: std::collections::HashMap::new(),
            obj_type_params: HashMap::new(),
            cell_defs: HashMap::new(),
            cell_state_types: HashMap::new(),
            cell_wires: Vec::new(),
            cell_trigger_bindings: Vec::new(),
            optimize_budget: 256,
            // 2026-07-31: Phase 3 (§8.2) — arena/stack sizing comes from
            // config/ir-lowering.toml instead of hardcoded literals.
            arena_initial_size: crate::config_tuning::ir_lowering().arena_initial_size,
            stack_threshold: crate::config_tuning::ir_lowering().stack_threshold,
            optimize_report: false,
            optimize_size: None,
            pgo_profile: None,
            dead_info_disabled: false,
            emit_remarks: false,
            has_cycles: false,
            state_size_bytes: 0,
            transition_graph: None,
            thread_plan: crate::analysis::thread_plan::ThreadPlan::default(),
            web_commit_writes: std::collections::HashMap::new(),
            spawn_pools: std::collections::HashMap::new(),
            dependent_pools: std::collections::HashMap::new(),
            spawn_storage: std::collections::HashMap::new(),
            boxed_offsets: std::collections::HashMap::new(),
            heap_columns: std::collections::HashMap::new(),
            // 2026-07-31: Phase 2 measurement passes (plan §7) — stored on the
            // context so every emission consumer reads frontend analysis instead
            // of re-walking bodies. Set once in generate() from AnalysisResults.
            density: std::collections::HashMap::new(),
            inline_decisions: std::collections::HashMap::new(),
            node_inline_decisions: std::collections::HashMap::new(),
            modulo_partition: None,
            iter_bounds: HashMap::new(),
            state_ptr_param: "ptr noundef noalias nocapture align 8 %state".to_string(),
            needs_arena: HashSet::new(),
            int_bits: 64,
            target_triple: "x86_64-unknown-linux-gnu".to_string(),
            data_layout: Some(
                "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
                    .to_string(),
            ),
            is_embedded: false,
            linker_script: None,
            isr_mechanism: None,
            state_is_global: false,
            type_universe: None,
            operator_defs: HashMap::new(),
            casting_graph: Some(crate::casting::graph::CastingGraph::new()),
            webstack_enabled: false,
            browser_frames: false,
            web_max_entries: 0,
            dep_graph: DependencyGraph {
                topo_order: Vec::new(),
                bit_index: HashMap::new(),
                dependencies: HashMap::new(),
                dependents: HashMap::new(),
                is_trg: HashSet::new(),
                all_vars: HashSet::new(),
            },
            // 2026-07-28: Phase H.0 — consumer-metadata (`attr`) registry for hints.
            // Each backend loads its own MetadataRegistry instance from the embedded
            // config/meta-vocab.dbv file. The registry maps (key, value) metadata pairs
            // to backend-specific IR attributes (e.g., ("readonly", "*") → "readonly").
            metadata_registry: crate::backend::metadata::MetadataRegistry::load(),
            parallel_loops: crate::analysis::parallel_loop::ParallelLoopAnalysis::default(),
        }
    }
}

// ── FunctionContext ────────────────────────────────────────────────────
//
// Per-function/transaction mutable state. Instantiated at the start of
// each function emission and discarded at the end. Previously these fields
// lived on LlvmBackend and required manual save/restore when inlining
// transaction bodies — a constant source of state contamination bugs.
//
// When inlining, clone this struct before entering the inline body and
// restore it after. FunctionContext implements Clone for this purpose.
/// A let-bound closure: its parameter names, body, and the free variables it
/// captures (env slots). Used by the escaping-closure lowering: `let f =
/// lambda` allocates an env block `[fn_ptr, cap1..capN]`; calls go indirect
/// through the stored fn_ptr.
#[derive(Debug, Clone)]
pub struct ClosureDef {
    pub params: Vec<String>,
    /// 2026-11-09 (H5 seam refactor): closure bodies are HIR.
    pub body: crate::hir::expr::HirExpr,
    /// Free variables of the body (idents not bound by params/lets) captured
    /// by value into the env block at creation.
    pub free_vars: Vec<String>,
}

/// A closure awaiting its top-level function emission at the end of the
/// module. The closure value is a heap env block; the function reads captured
/// vars from it and returns the body's value.
#[derive(Debug, Clone)]
pub struct PendingClosure {
    pub symbol: String,
    pub params: Vec<String>,
    /// 2026-11-09 (H5 seam refactor): closure bodies are HIR.
    pub body: crate::hir::expr::HirExpr,
    pub free_vars: Vec<String>,
}

/// 2026-12-02 (#202 re-disposition): a defn name passed as a function value.
/// The closure ABI is fully boxed i64 (`define i64 @briev_closure_N(ptr %env,
/// i64 %p..)`) while a defn's ABI is native widths (+ hidden state/sret for
/// stateful shapes), so env slot 0 must point at a BRIDGE that unboxes the
/// args, calls the defn, and boxes the result — never at the defn itself.
#[derive(Debug, Clone)]
pub struct PendingDefnBridge {
    pub symbol: String,
    pub defn: String,
    /// The defn's declared parameter types (boxed i64 in, native out).
    pub param_tys: Vec<crate::ast::Type>,
    /// The defn's declared return type (native in, boxed i64 out).
    pub ret_ty: crate::ast::Type,
}

/// 2026-08-06 (fix): the free variables a closure captures — every identifier
/// in the body not bound by the closure's params (or a nested lambda/block
/// let). Intrinsic names (`x#`) are excluded. Order is deterministic (first
/// appearance) so the env slot layout is stable.
pub fn collect_free_vars(body: &crate::ast::Expr, params: &[String]) -> Vec<String> {
    let mut bound: std::collections::HashSet<String> = params.iter().cloned().collect();
    let mut free: Vec<String> = Vec::new();
    collect_free_expr(body, &mut bound, &mut free);
    free
}

fn collect_free_expr(
    e: &crate::ast::Expr,
    bound: &mut std::collections::HashSet<String>,
    free: &mut Vec<String>,
) {
    match e {
        crate::ast::Expr::Identifier(n) => {
            if !bound.contains(n) && !n.ends_with('#') && !free.contains(n) {
                free.push(n.clone());
            }
        }
        crate::ast::Expr::Lambda(params, body) => {
            let mut nested = bound.clone();
            for p in params {
                nested.insert(p.clone());
            }
            collect_free_expr(body, &mut nested, free);
        }
        crate::ast::Expr::Block(stmts) => {
            let mut nested = bound.clone();
            collect_free_stmts(stmts, &mut nested, free);
        }
        crate::ast::Expr::BinaryOp(_, l, r) => {
            collect_free_expr(l, bound, free);
            collect_free_expr(r, bound, free);
        }
        crate::ast::Expr::UnaryOp(_, v)
        | crate::ast::Expr::Cast(v, _)
        | crate::ast::Expr::IsType(v, _)
        | crate::ast::Expr::Consume(v)
        | crate::ast::Expr::Deref(v)
        | crate::ast::Expr::AddrOf(v)
        | crate::ast::Expr::Reflect(v, _, _)
        | crate::ast::Expr::Within(v, _) => collect_free_expr(v, bound, free),
        crate::ast::Expr::Call(_, args, _)
        | crate::ast::Expr::List(args)
        | crate::ast::Expr::Tuple(args) => collect_free_exprs(args, bound, free),
        crate::ast::Expr::StructLiteral { fields, .. } => {
            for (_, v) in fields {
                collect_free_expr(v, bound, free);
            }
        }
        crate::ast::Expr::Index(o, i) => {
            collect_free_expr(o, bound, free);
            collect_free_expr(i, bound, free);
        }
        crate::ast::Expr::Slice {
            array,
            start,
            end,
            stride,
        } => {
            collect_free_expr(array, bound, free);
            for b in [start, end, stride].into_iter().flatten() {
                collect_free_expr(b, bound, free);
            }
        }
        crate::ast::Expr::Field(o, _) => collect_free_expr(o, bound, free),
        crate::ast::Expr::If(c, t, f) => {
            collect_free_expr(c, bound, free);
            collect_free_expr(t, bound, free);
            if let Some(f) = f {
                collect_free_expr(f, bound, free);
            }
        }
        crate::ast::Expr::Match(s, arms) => {
            collect_free_expr(s, bound, free);
            for arm in arms {
                if let Some(g) = &arm.guard {
                    collect_free_expr(g, bound, free);
                }
                collect_free_expr(&arm.body, bound, free);
            }
        }
        crate::ast::Expr::MethodCall(recv, _, args, _) => {
            collect_free_expr(recv, bound, free);
            collect_free_exprs(args, bound, free);
        }
        crate::ast::Expr::PluginIntercept { args, .. } => {
            collect_free_exprs(args, bound, free);
        }
        crate::ast::Expr::Exists(_) => {}
        _ => {}
    }
}

/// Recurse into a list of expressions (list-like shapes).
fn collect_free_exprs(
    es: &[crate::ast::Expr],
    bound: &mut std::collections::HashSet<String>,
    free: &mut Vec<String>,
) {
    for e in es {
        collect_free_expr(e, bound, free);
    }
}

/// Recurse into a block's statements, tracking local `let` bindings so a
/// local let is not captured as free.
fn collect_free_stmts(
    stmts: &[crate::ast::Statement],
    bound: &mut std::collections::HashSet<String>,
    free: &mut Vec<String>,
) {
    for s in stmts {
        match s {
            crate::ast::Statement::Let { name, expr, .. } => {
                if let Some(e) = expr {
                    collect_free_expr(e, bound, free);
                }
                bound.insert(name.clone());
            }
            crate::ast::Statement::Term(Some(v))
            | crate::ast::Statement::EndProgram(Some(v))
            | crate::ast::Statement::Tail(v) => collect_free_expr(v, bound, free),
            crate::ast::Statement::Expression(v)
            | crate::ast::Statement::Gate(v)
            | crate::ast::Statement::Wait(v) => collect_free_expr(v, bound, free),
            crate::ast::Statement::Assign(_, v) => collect_free_expr(v, bound, free),
            _ => {}
        }
    }
}

/// 2026-11-16 (M2 tail-loop owned destruction): one loop-carried parameter
/// slot that holds heap storage the loop re-allocates on every backedge.
///
/// The lowered loop stores each new value into `slot`, dropping the previous
/// one. The frontend records the slot only after proving the callers' side of
/// ownership: every call site passes either an inline fresh allocation (which
/// the callee then owns outright) or static storage nothing owns. In the first
/// case the loop frees the previous value on every backedge including the
/// first; in the second a `first` bit skips iteration 1, whose value is the
/// caller's literal. `exit_transfers` records that the base case returns the
/// final value to the caller, which then owns it — the exit path must not free
/// it.
#[derive(Debug, Clone)]
pub struct TailOwnedSlot {
    /// Parameter index in the lowered defn's parameter list.
    pub index: usize,
    /// Parameter name — the binding the shared release lane frees.
    pub param: String,
    /// Parameter slot (`tpsl*`) holding the current i64 value.
    pub slot: String,
    /// `first` bit alloca (i1), present only when the frontend could not prove
    /// that the FIRST backedge may free (a caller passed static storage).
    pub flag: Option<String>,
    /// Which destructor the slot's value needs.
    pub storage: crate::hir::stmt::StorageKind,
    /// Base case hands the value to the caller: do not free at exit.
    pub exit_transfers: bool,
}

/// A recorded width, stamped with the body that recorded it.
///
/// 2026-11-25 (Golden Rule 26): register names restart at every body boundary
/// (`begin_function` zeroes `txn_counter`), so a NAME does not identify a value
/// across bodies. The epoch is what does: a fact carries the body that produced it,
/// so a reader can tell a fact about *this* `%t7` from a fact about the previous
/// body's `%t7` instead of trusting insertion order.
///
/// Without it, the only way to keep the channel honest was to clear it in every
/// reset path — discipline at five call sites, two of which were forgotten (issue
/// #119, then #163/#164). Adding the provenance set `counter_scoped_regs` in S2 was
/// the tell: the map needed a lifetime, so give the fact one instead of giving the
/// map a rule.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WidthFact {
    /// The epoch of the body that produced the record.
    pub epoch: u64,
    /// The LLVM type the defining instruction actually emitted.
    pub llvm_ty: String,
}

/// The representation channel: what LLVM type each register was emitted as, and
/// WHICH BODY said so.
///
/// It is a type rather than a bare `HashMap` so the epoch cannot be forgotten. Every
/// `insert` stamps the channel's current epoch and every `get` still answers the old
/// question, which is why this replaced `HashMap<String, String>` without touching an
/// emission site: the invariant moved into the container instead of into the habits
/// of ~40 call sites.
///
/// Reads are `get` (any epoch — a mid-body restart preserves facts) and
/// `get_current` (this body only). A FUNCTION boundary clears the channel
/// (`begin_function`), so no fact survives across a `define`.
#[derive(Clone, Debug, Default)]
pub struct WidthChannel {
    facts: HashMap<String, WidthFact>,
    epoch: u64,
    fragments: Vec<WidthCheckpoint>,
}

// 2026-12-27: speculative fragments can overwrite an existing fact, clear
// the channel or nest. Save only the first previous value of each touched
// register, so many small operands never copy the whole growing function.
#[derive(Clone, Debug)]
struct WidthCheckpoint {
    epoch: u64,
    previous: HashMap<String, Option<WidthFact>>,
}

impl WidthChannel {
    pub(super) fn begin_fragment(&mut self) {
        self.fragments.push(WidthCheckpoint {
            epoch: self.epoch,
            previous: HashMap::new(),
        });
    }

    fn remember(&mut self, reg: &str) {
        let Some(checkpoint) = self.fragments.last_mut() else {
            return;
        };
        checkpoint
            .previous
            .entry(reg.to_owned())
            .or_insert_with(|| self.facts.get(reg).cloned());
    }

    pub(super) fn finish_fragment(&mut self, commit: bool) {
        let checkpoint = self.fragments.pop().expect("paired width fragment");
        if commit {
            if let Some(parent) = self.fragments.last_mut() {
                for (reg, prior) in checkpoint.previous {
                    parent.previous.entry(reg).or_insert(prior);
                }
            }
            return;
        }
        self.epoch = checkpoint.epoch;
        for (reg, prior) in checkpoint.previous {
            if let Some(fact) = prior {
                self.facts.insert(reg, fact);
            } else {
                self.facts.remove(&reg);
            }
        }
    }

    fn record(&mut self, reg: String, llvm_ty: String) -> Option<String> {
        self.remember(&reg);
        let epoch = self.epoch;
        self.facts
            .insert(reg, WidthFact { epoch, llvm_ty })
            .map(|old| old.llvm_ty)
    }

    /// Record that `reg` was emitted as `llvm_ty`, in the current epoch.
    ///
    /// Same signature as `HashMap::insert`, so a caller that used the map directly
    /// keeps compiling — and can no longer record an unstamped fact.
    pub fn insert(&mut self, reg: String, llvm_ty: String) -> Option<String> {
        if std::env::var_os("BRIEV_DBG_INS").is_some()
            && (reg.starts_with("%ac") || (reg == "%t8" && llvm_ty == "i32"))
        {
            let at = std::panic::Location::caller();
            eprintln!(
                "[ins-ac] {reg} = {llvm_ty} <- {}:{} epoch={}",
                at.file(),
                at.line(),
                self.epoch
            );
            if reg == "%ac0" {
                let bt = std::backtrace::Backtrace::force_capture();
                let frames: Vec<String> = bt
                    .to_string()
                    .lines()
                    .filter(|l| l.contains("briev_compiler"))
                    .take(4)
                    .map(|l| l.trim().to_string())
                    .collect();
                eprintln!("[ac0-bt] {}", frames.join(" | "));
            }
        }
        self.record(reg, llvm_ty)
    }

    /// The recorded type for `reg`, from any epoch.
    ///
    /// A body's own facts are what a consumer wants; a previous body's fact is
    /// only reachable where a mid-body restart (`restart_register_names`)
    /// deliberately preserves it, so this stays the any-epoch read and
    /// `begin_function` clears the channel at a real function boundary.
    pub fn get(&self, reg: &str) -> Option<&String> {
        self.facts.get(reg).map(|f| &f.llvm_ty)
    }

    /// The recorded type for `reg` if THIS epoch recorded it — the honest question.
    pub fn get_current(&self, reg: &str) -> Option<&String> {
        self.facts
            .get(reg)
            .filter(|f| f.epoch == self.epoch)
            .map(|f| &f.llvm_ty)
    }

    /// The full fact, epoch included.
    pub fn fact(&self, reg: &str) -> Option<&WidthFact> {
        self.facts.get(reg)
    }

    /// The current epoch. Bumped only when register names restart.
    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    /// Start a new epoch: facts recorded from now on belong to a new body.
    fn start_epoch(&mut self) {
        self.epoch = self.epoch.wrapping_add(1);
    }

    pub fn clear(&mut self) {
        if let Some(checkpoint) = self.fragments.last_mut() {
            for (reg, fact) in self.facts.drain() {
                checkpoint.previous.entry(reg).or_insert(Some(fact));
            }
            return;
        }
        self.facts.clear();
    }

    pub fn remove(&mut self, reg: &str) -> Option<String> {
        self.remember(reg);
        self.facts.remove(reg).map(|f| f.llvm_ty)
    }

    pub fn is_empty(&self) -> bool {
        self.facts.is_empty()
    }

    pub fn len(&self) -> usize {
        self.facts.len()
    }

    /// Deterministic iteration (sorted by register) for tests and any IR-affecting walk.
    pub fn iter_sorted(&self) -> Vec<(&String, &WidthFact)> {
        let mut out: Vec<(&String, &WidthFact)> = self.facts.iter().collect();
        out.sort_by(|a, b| a.0.cmp(b.0));
        out
    }

    /// Harvest defined-width facts from the emitted text, stamped with THIS epoch.
    ///
    /// 2026-11-25 (stage B'): the emitted text is the one recorder that cannot
    /// forget — it IS the emission. Harvesting on read (the helper calls this
    /// right before choosing a width) means every definition already written to
    /// `out` is visible, which is exactly the set LLVM text guarantees precedes
    /// any use. `state` carries the parse position across calls so re-harvesting
    /// a grown buffer costs only its suffix.
    pub fn harvest_new_definitions(
        &mut self,
        text: &str,
        state: &mut crate::ir_verify::HarvestState,
    ) {
        state.harvest_new(text, |reg, ty| match reg {
            // A define crossed: names from the previous function are gone. Keep
            // only this function's facts — a fact about another body's `%t46`
            // typed a call argument here (measured, accel_lane_report). The
            // epoch advances with the define, so EVERY function boundary is
            // honoured even where no begin_function runs (plain defns share
            // one emission epoch; bit_string_roundtrip_wasm's widen_bits
            // poisoned main's `%t8` otherwise).
            None => {
                self.epoch = self.epoch.wrapping_add(1);
                self.clear();
            }
            Some(reg) => {
                self.record(reg.to_owned(), ty.to_owned());
            }
        });
    }
}

/// SPEC §2.4 (`approx`/`exact`, the numeric ambiguity pair): the default is
/// PRECISE — float operations evaluate in source order, so the CPU emitter
/// writes bare `fadd`/`fmul` and the optimiser may neither reassociate nor
/// contract them. `approx` on the enclosing node/txn/defn licenses both for
/// its own float arithmetic.
///
/// 2026-12-13: the declaration existed in the spec and the parser, and the GPU
/// planner consumed it (cooperative float reduce), but the CPU backend had no
/// consumer at all — so an author who wrote `approx` got strictly-ordered
/// scalar code with no way to express the licence they had declared. This is
/// that consumer.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum FloatLicence {
    /// Source-order IEEE arithmetic (the default).
    #[default]
    Precise,
    /// `approx`: reassociation and FMA contraction are licensed.
    Approx,
}

impl FloatLicence {
    /// The LLVM instruction flags for a float arithmetic op. Empty for the
    /// precise default, so the emitted text is unchanged there.
    pub fn flags(self) -> &'static str {
        match self {
            FloatLicence::Precise => "",
            FloatLicence::Approx => " reassoc contract",
        }
    }

    /// The licence a callable's declared modifier names carry. `exact` and the
    /// absent case are both precise (SPEC §2.4: `exact` is an assertion), and
    /// `seq` outranks `approx` — it pins the order of effects, so its float
    /// accumulation stays source-ordered even beside a declared `approx`.
    pub fn from_names<I, S>(names: I) -> FloatLicence
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let mut approx = false;
        for name in names {
            match name.as_ref() {
                // `parallel` implies `approx` for the loop it annotates
                // (SPEC §11.4); it is a standalone keyword, not a foreach
                // modifier, so the parser never combines it with exact/seq.
                "approx" | "parallel" => approx = true,
                // SPEC §2.4 precedence: seq > exact > approx > precise.
                "exact" | "seq" => return FloatLicence::Precise,
                _ => {}
            }
        }
        if approx {
            FloatLicence::Approx
        } else {
            FloatLicence::Precise
        }
    }
}

// 2026-12-27: restore only names declared by a guard. Slot contents,
// emitted register facts and counters still belong to the enclosing function.
#[derive(Clone, Debug)]
pub(super) struct GuardLocal {
    temp: Option<String>,
    temp_ty: Option<Type>,
    value: Option<String>,
    ty: Option<Type>,
    original: Option<Type>,
    image: Option<String>,
    task: bool,
    volatile: bool,
    closure: Option<ClosureDef>,
    dynamic: Option<crate::analysis::dyn_concrete_sets::DynCollectionInfo>,
}

impl FunctionContext {
    pub(super) fn guard_declaration(&mut self, name: &str) -> bool {
        self.guard_bindings.declare(name, || GuardLocal {
            temp: self.last_val_temps.get(name).cloned(),
            temp_ty: self.last_val_types.get(name).cloned(),
            value: self.let_bindings.get(name).cloned(),
            ty: self.let_binding_types.get(name).cloned(),
            original: self.let_original_types.get(name).cloned(),
            image: self.struct_literal_allocas.get(name).cloned(),
            task: self.task_handle_names.contains(name),
            volatile: self.volatile_locals.contains(name),
            closure: self.closure_lets.get(name).cloned(),
            dynamic: self.dyn_boxed_bindings.get(name).cloned(),
        })
    }

    pub(super) fn leave_guard(&mut self) {
        use crate::ast_helpers::{restore_binding, restore_membership};
        for (name, old) in self.guard_bindings.leave() {
            restore_binding(&mut self.last_val_temps, &name, old.temp);
            restore_binding(&mut self.last_val_types, &name, old.temp_ty);
            restore_binding(&mut self.let_bindings, &name, old.value);
            restore_binding(&mut self.let_binding_types, &name, old.ty);
            restore_binding(&mut self.let_original_types, &name, old.original);
            restore_binding(&mut self.struct_literal_allocas, &name, old.image);
            restore_binding(&mut self.closure_lets, &name, old.closure);
            restore_binding(&mut self.dyn_boxed_bindings, &name, old.dynamic);
            restore_membership(&mut self.task_handle_names, &name, old.task);
            restore_membership(&mut self.volatile_locals, &name, old.volatile);
        }
    }
}

#[derive(Debug, Clone)]
pub struct FunctionContext {
    // SSA register counters. `txn_counter` is rewound to 0 by every body boundary
    // (`begin_function`, `reset_register_names`, `restart_register_names`), so the
    // names `%t0`, `%t1`, … are REUSED by every body and identify nothing on their
    // own. What keeps facts about a name honest is `body_epoch`, which only ever
    // moves forward. (Until 2026-11-25 this comment claimed the counters were never
    // rewound, which is the opposite of what the code does — a stale comment about
    // the very fact the width channel depends on.)
    /// D6: the active bounded-loop destination plan. All phi/state decisions
    /// query this instead of a propagated name set.
    pub current_loop_engine: Option<crate::analysis::destination_model::LoopEnginePlan>,
    pub txn_counter: usize,
    pub within_counter: usize,
    /// Cursor into the active output. A module can span many functions and
    /// a body can open nested instruction fragments. Switch cursors explicitly
    /// at those boundaries so fragment offsets never index the parent text.
    pub(crate) harvest_state: crate::ir_verify::HarvestState,
    /// Arena bump counter for unique per-allocation register names
    pub arena_counter: usize,
    /// (2026-11-25, stage C) The per-name provenance set that used to live here
    /// (`counter_scoped_regs`) is GONE: the harvest drops facts at every `define`,
    /// and every counter restart starts an epoch, so a fact in the channel is
    /// either this body's or invisible. Provenance was scaffolding for the
    /// migration; the epoch replaced it.
    // Local variable bindings (let x = ...)
    pub let_bindings: HashMap<String, String>,
    pub let_binding_types: HashMap<String, Type>,
    pub let_original_types: HashMap<String, Type>,
    /// 2026-07-18: Tracks which let-bindings point to allocas (vs SSA registers).
    pub let_binding_allocas: HashSet<String>,
    /// 2026-12-26 (PE-5 C3): private scalar slots whose physical width was
    /// narrowed from the target word to a proven narrower signed width.
    /// Keyed by the alloca register so the fact travels with the slot value.
    pub narrowed_slots: HashMap<String, String>,
    /// 2026-10-22: reassigned ABI parameters retain their native physical type.
    /// Entry slots dominate skipped logical branches; retire with typed locals.
    pub native_parameter_slots: HashSet<String>,
    pub(super) guard_bindings: crate::ast_helpers::GuardBindings<GuardLocal>,
    /// 2026-08-04 (compiler-in-Briev): top-level `let name` bindings that are
    /// reassigned somewhere in the body (incl. inside when/if/foreach blocks).
    /// Pre-declared as allocas at the function ENTRY so a reassignment inside a
    /// guard/loop body stores into an entry-block alloca — emitting the demotion
    /// alloca at the assignment site violated LLVM dominance (alloca in
    /// guard.thenN, load in guard.endN → "Instruction does not dominate all
    /// uses"). Value is the let's declared type (None = untyped).
    pub reassigned_lets: HashMap<String, Option<Type>>,
    /// 2026-08-01 (audit): regs produced by boxing a Bool/Char/Data param
    /// (zext from the native width to i64) at defn entry. The Print#
    /// convenience intrinsic dispatches on the declared protocol category
    /// (Bool → __print_bool, Char → __print_char) — a boxed Bool reg is
    /// already i64 0/1, so it must be passed directly; a native i8 Bool
    /// (literal/let/field) needs a zext first.
    pub boxed_scalar_regs: HashSet<String>,
    /// 2026-08-26 (async Phase C): registers holding TASK handles (returned
    /// by a defn spawn, or moved from another task handle binding). `free x;`
    /// consults this set: task handles cancel through @briev_task_cancel,
    /// ordinary locals keep the destroy path.
    pub task_handle_regs: HashSet<String>,
    /// 2026-08-26 (async Phase C): BINDING names whose value is a task
    /// handle — populated at the let/assign sites whose RHS spawns a defn
    /// (or moves another handle). `free x;` cancels iff x is here.
    pub task_handle_names: HashSet<String>,
    /// 2026-08-01 (Phase 3): registers consumed by an `Expr::Consume` since the
    /// last statement boundary. The backing is destroyed (strategy-aware free)
    /// after the consuming op has used the value — drained by
    /// `emit_statement_sequence`.
    pub pending_consumes: Vec<String>,
    /// 2026-07-24: Tracks the original alloca register for struct literal values.
    /// Keyed by variable name. When &x is taken on a struct-typed let binding,
    /// this map provides the stack alloca pointer instead of the ptrtoint result.
    pub struct_literal_allocas: HashMap<String, String>,
    /// 2026-08-13 (reactor fix): struct-literal `alloca` instructions deferred
    /// by emit_struct_literal while `defer_struct_allocas` is set, flushed to
    /// the function entry / loop preheader by flush_pending_struct_allocas. An
    /// alloca left inside a reactor loop body makes clang -O3 peel the loop and
    /// emit a bogus exit assumption — the node fires once.
    pub pending_struct_allocas: Vec<String>,
    /// 2026-08-13: while true, emit_struct_literal/emit_struct_array write
    /// their alloca to `pending_struct_allocas` instead of the output. Set by
    /// the reactor loop builders around the in-loop body emission (and by
    /// emit_definition), so in-loop struct literals hoist to the preheader.
    pub defer_struct_allocas: bool,

    /// 2026-12-01 (#190): a struct literal in a match arm that RETURNS the
    /// struct must be heap-allocated, not stack-allocated. The stack frame
    /// image dies when the function returns, so a `ptrtoint` handle to it
    /// would be a dangling pointer. This flag forces heap placement while
    /// set (emitted by `emit_match` before each arm body).
    pub match_arm_return_struct: bool,

    /// 2026-07-31 (A5): active obj-member `self` binding — (struct type name,
    /// self pointer register). While set, a bare identifier naming a slot of
    /// the struct resolves to `getelementptr self + offset` + load (read) or
    /// store (write), so `txn push(val) { data[len] = val; len = len + 1; }`
    /// mutates the receiver instance.
    pub self_binding: Option<(String, String)>,
    /// 2026-10-12 (SPEC §8.6.1 Option B): the COLLECTION BINDING whose element
    /// is currently being read (set by the Index arm's tier2 `op At` dispatch
    /// and restored after). While set, the inner `data[i]` load knows the
    /// collection's frontend `dyn_collection_info` and can reconstruct the
    /// fat pointer for a tagged `dyn` element (a 16-byte box `[tag, payload]`
    /// → the 24-byte fat pointer the dispatch machinery consumes). `None` for
    /// a non-collection index or a non-dyn element.
    pub current_dyn_collection: Option<String>,
    /// 2026-10-12 (SPEC §8.6.1 Option B): the FUNCTION-LOCAL bindings whose
    /// value is a boxed `Collection<dyn Trait>` (construct_local_collection
    /// boxed every element at the literal), with their per-collection concrete
    /// info (the tag→concrete mapping the read path's table slot needs).
    /// Per-function — no cross-function name collisions; the element read path
    /// consults it (with the top-level `dyn_collection_info`) to decide the
    /// box reconstruction.
    pub dyn_boxed_bindings:
        std::collections::HashMap<String, crate::analysis::dyn_concrete_sets::DynCollectionInfo>,
    /// 2026-08-07 (object instance pools): the unpacked obj instance prefix
    /// (`st`) while emitting a member body. Bare member names (`data`, `len`)
    /// resolve to the `{prefix}.{member}` top-level field slots instead of a
    /// boxed self address. The second element is the pool ROW register —
    /// "0" for a static instance, the handle's register for a spawned one.
    pub self_prefix: Option<(String, String)>,
    /// 2026-08-17 (foreach break): stack of the innermost enclosing foreach's
    /// `end` labels. Pushed when a `foreach` body begins, popped after. A
    /// `break;` emits `br label %<top>` — the nearest enclosing foreach end.
    pub foreach_break_labels: Vec<String>,

    // Register type caches
    pub reg_float_cache: HashMap<String, String>,
    pub reg_type_cache: HashMap<String, Type>,

    // ── ⚠  NON-DETERMINISM WARNING ⚠  ─────────────────────────────────
    //
    // Every HashMap below is iterated during LLVM IR emission (phi header
    // creation, ssa_old cache setup, latch backedge, commit block stores,
    // post-loop loads, etc.).  Rust's HashMap uses SipHash with a random
    // seed per process, so iteration order differs EVERY COMPILATION.
    //
    // THIS IS A BUG if the iteration order determines LLVM IR instruction
    // order.  LLVM's optimizer (SROA, GVN, vectorizer) is phi-order-sensitive
    // — different phi node orderings produce different optimized code,
    // causing up to ~9% benchmark-to-benchmark performance variation.
    //
    // If you add a new for-loop over any of these maps for code generation,
    // you MUST sort the entries by key before iterating:
    //
    //   let mut sorted: Vec<_> = map.iter().map(|(k,v)| (k.clone(),v.clone())).collect();
    //   sorted.sort_by_key(|(k,_)| k.clone());
    //   for (key, val) in &sorted { ... }
    //
    // The same applies if you add a NEW HashMap that will be iterated for
    // code emission.  HashMaps used solely for O(1) lookups are fine.
    // See docs/plans/2026-07-06-ir-determinism-and-benchmark-strategy.md
    // and commit 139c345 for the full fix history.
    //
    // ────────────────────────────────────────────────────────────────────
    pub ssa_old_int_regs: HashMap<String, String>,
    pub ssa_old_float_regs: HashMap<String, String>,
    pub pending_phi_backedge: HashMap<String, String>,
    pub phi_field_regs: HashMap<String, String>,
    pub backedge_field_regs: HashMap<String, String>,
    pub used_phi_loop: bool,
    pub phi_induction_reg: Option<(String, String, String)>,
    pub loop_exit_label: Option<String>,

    // Function-level state flags
    pub terminated: bool,
    /// 2026-08-26 (async Phase D): true while emitting a `__task_*_seg<k>`
    /// body — an unready port read may suspend (returns the BLOCKED
    /// aggregate); anywhere else it traps (top-level reads gate on::Ready).
    pub is_task_segment: bool,
    /// 2026-07-27: Name of the transaction/function being compiled.
    /// Used as key for CompilerContext.needs_arena lookup.
    pub txn_name: String,
    /// SPEC §2.4 numeric ambiguity: `approx` on the enclosing callable is the
    /// only licence that reaches CPU codegen. `begin_function` resets it to
    /// the precise default, so a body boundary nobody wired emits bare
    /// arithmetic (the status quo) instead of silently licensing rounding.
    pub float_licence: FloatLicence,
    /// 2026-12-17 (parallel-foreach): the licence declared by the enclosing
    /// callable (node/txn/defn). Nested `foreach` loops without their own
    /// numeric modifier restore to this value instead of inheriting a
    /// transient outer `parallel` loop's licence.
    pub callable_float_licence: FloatLicence,
    pub returns_i64: bool,
    pub fn_ret_ty: String,
    pub main_body: bool,
    pub in_callable_txn: bool,
    /// An inlined member returns to its enclosing transaction; it cannot
    /// publish that transaction's partially updated browser state.
    pub in_inline_member: bool,
    /// Local continuation for a bare return from an inlined member body.
    pub inline_member_exit: Option<String>,
    /// 2026-10-21 (plain-context experiment): the `%plain` pointer parameter
    /// for the current function/main. Plain loads/stores GEP through it.
    pub plain_ptr: Option<String>,
    /// 2026-10-21 (effect-state-carry experiment): add loop-carried SSA
    /// phis for plain effect fields to the selected direct-Float loop.
    pub effect_carry: bool,
    /// 2026-10-21 (ptr-provenance CI): raw Ptr<T> scalar accesses inside a
    /// defn that takes a Ptr parameter are volatile. The canonical-pointer
    /// path is insufficient across sibling inlined defns on LLVM 18; retire
    /// this when interprocedural provenance is carried explicitly.
    pub volatile_raw_ptr_params: bool,
    /// 2026-10-21 (P2-1 InlineLocal): preallocated entry slots for local
    /// enum constructors whose uses are local match/tag/payload consumers.
    pub enum_inline_slots: HashMap<String, String>,
    /// Active slot while emitting one eligible constructor initializer.
    pub enum_construct_slot: Option<String>,
    /// 2026-10-21 (P2-1 ReturnedSmall): hidden caller slot for an
    /// enum-returning defn, active only in return context.
    pub enum_out_slot: Option<String>,
    /// Concrete enum type owned by `enum_out_slot`. A nested enum constructor
    /// with a different expected type must NOT reuse this slot.
    pub enum_out_type: Option<crate::ast::Type>,
    pub enum_return_context: bool,
    pub enum_out_busy: bool,
    /// 2026-10-30 (D4): hidden caller-owned object image and its declared type.
    pub object_out_slot: Option<String>,
    pub object_out_type: Option<crate::ast::Type>,
    pub object_return_context: bool,
    /// Active caller image while emitting one object-sret call initializer.
    pub object_sret_call_slot: Option<String>,
    /// Raw R1 owner (`defn:name`, `txn:name`) for destination-plan lookups.
    pub destination_owner: Option<String>,
    /// 2026-10-21 (B0 nested enum layout): concrete enum instance expected at
    /// the current expression site (empty = unknown/boxed fallback).
    pub expected_enum_type: Option<crate::ast::Type>,
    /// 2026-12-02 (issue #196): the APPLIED expected type of a generic struct
    /// being constructed at the current site (`let b: Box<S> = Box { .. }`).
    /// When set and it names this literal's base, the struct image uses the
    /// substituted (mono) layout instead of the base generic's — so a field of
    /// the concrete param type stores the same way the projection resolves it.
    /// Threading: set at the let site, consumed (and cleared) by the image
    /// allocator. Undo: drop the field + the resolve_struct_mono consumer.
    pub expected_struct_type: Option<crate::ast::Type>,
    /// 2026-10-29 (enum value model groundwork): representation of registers
    /// known to carry a concrete enum value rather than a legacy handle.
    /// Groundwork only; codegen does not consume this yet.
    pub enum_register_reprs: HashMap<String, crate::analysis::enum_layout::EnumValueRepr>,
    /// Declared Briev return type of the current defn, used to seed
    /// `expected_enum_type` for term/tail expressions.
    pub item_return_type: Option<crate::ast::Type>,
    /// Caller slots for enum-returning sret calls bound to local lets.
    pub sret_call_slots: HashMap<String, String>,
    /// Entry-block result slots for all sret call sites in the current
    /// function, grouped by callee. Resolved in emission order so nested and
    /// loop-local sret calls cannot ratchet the wasm stack pointer.
    pub sret_entry_slots: HashMap<String, Vec<String>>,
    pub sret_entry_next: HashMap<String, usize>,
    /// Active slot while marshaling one eligible sret call.
    pub sret_call_slot: Option<String>,
    /// Hidden hoisted sret slot parameter for the current tail-recursive
    /// defn, keyed by the sret callee.
    pub hoisted_sret_params: HashMap<String, String>,
    /// 2026-11-22 (issue #153): the LLVM float width a LITERAL must be
    /// encoded at, when the enclosing statement knows its declared type
    /// (`let a: Float64 = 0.1`). Read-and-clear by the literal leaf
    /// emitters, so a nested literal can never inherit an outer width by
    /// accident. None ⇒ the binary32 default, i.e. the previous behaviour.
    pub pending_float_width: Option<String>,
    /// Current defn when emitting a hoisted recursive body.
    pub tail_loop_fn: Option<String>,
    /// Direct self-tail-recursion lowering: current loop header and the
    /// per-parameter alloca slots. `(slot, internal LLVM type)`.
    pub tail_loop_header: Option<String>,
    pub tail_param_slots: Vec<(String, String)>,
    /// The just-emitted expression ended in a lowered tail backedge; the
    /// enclosing `term` must not add a second block terminator.
    pub tail_loop_backedge: bool,
    /// Hidden carrier slot per loop-carried parameter index.
    pub carrier_params: HashMap<usize, String>,
    /// 2026-11-16 (M2 tail-loop owned destruction): the loop-carried owned
    /// storage slots of the CURRENT tail loop, with the `first` bit that keeps
    /// iteration 1 from freeing the caller's value.
    pub tail_owned_slots: Vec<TailOwnedSlot>,
    /// 2026-09-14 (machine-entry plan): the last Expression statement's value
    /// register — an expression-bodied defn (no `term`) returns it on
    /// fallthrough instead of the literal zero.
    pub last_expr_reg: Option<String>,
    /// The LLVM/Briev type of `last_expr_reg` (2026-11-10 fallthrough fix) —
    /// the return path needs it to convert to the declared return type
    /// (ptr/i64/float) instead of hardcoding zero/null.
    pub last_expr_ty: Option<Type>,
    pub callable_txn_result: Option<String>,
    pub callable_txn_post_label: Option<String>,
    /// 2026-07-26: Target label for [expr]; convergence gates.
    /// Set by callable-txn body entry. Gate emits `br i1 %cond, continue, convergence_target`
    /// when the condition is false, branching back to the convergence loop for retry.
    pub convergence_target: Option<String>,
    /// 2026-08-09 (Phase 10): `defer { ... }` bodies registered by the current
    /// transaction/reactive firing, in registration order. Flushed LIFO before
    /// every exit (term/rollback/fallthrough ret) via flush_defer_cleanup.
    /// 2026-11-12 (H5 phase C): each body carries its HIR lowering plus the
    /// SOURCE AST body, so the flush splices a declining native child instead
    /// of reconstructing one.
    pub defer_bodies: Vec<DeferCleanupBody>,
    /// 2026-08-04 (term-termination-diagnostics): label that a value-form
    /// `term <val>` / `term! <val>` in a VOID function branches to, unwinding
    /// the rest of the transaction body (interpreter TermReturn in
    /// src/interpreter/eval.rs). Set by the SSA main loop to the current
    /// txn's `.ssn_<name>` next-txn label so a terminating term skips the
    /// remaining statements of THIS txn without returning from the reactor.
    /// `None` in per-txn void functions (async/standalone/pre/callable) —
    /// there the term emits `ret void`. A bare `term;` / `term!;` is a
    /// convergence checkpoint and never uses this.
    pub void_txn_abort_label: Option<String>,
    /// 2026-10-16 (term-semantics plan §1): the ENCLOSING item's
    /// postcondition — bare `term;` is P-gated: evaluated at the term site,
    /// met → stop (defn: ret void; txn: br post/abort), unmet → continue.
    /// Set alongside `txn_name` at each body entry; `None`/`Bool(true)` =
    /// no P → unconditional stop.
    pub item_post: Option<crate::ast::Expr>,
    /// 2026-11-10: an internally folded txn keeps state in loop registers.
    /// A successful bare term must publish those registers before returning
    /// to the reactor. Scoped by emit_countable_loop_wrapped; retire with a
    /// unified loop-exit materialization path.
    pub counted_txn_term_publication: bool,

    // SSA state
    pub ssa_state_reg: Option<String>,
    pub param_slots: HashMap<String, String>,
    pub state_reg_name: String,

    // Arena allocator state (per-function)
    pub arena_slots: Option<(String, String, String)>,
    pub field_prealloc_info: HashMap<String, (String, String)>,

    // Whether the canonical loop bound is a compile-time constant
    // 2026-07-01: Enables post-inc comparison (counting-down loop) for
    // static bounds — LLVM can emit `add + jne` instead of `cmp + add + jl`.
    // For dynamic (runtime-determined) bounds, pre-inc comparison is used.
    pub is_static_bound: bool,

    // Accumulators flushed per-function
    // 2026-07-03: Full Statement blocks hoisted from body, not just field+intrinsic
    // pairs. Allows hoisting guards whose swan song references let-bindings (e.g.
    // `energy` in nbody) by re-emitting the entire guard body post-loop.
    pub pending_post_hoist: Vec<Vec<Statement>>,
    // 2026-09-07 (swan-song dominance fix): let-local names referenced by the
    // pending post-hoist. In the countable-loop body each such `let` binds
    // through a preheader-flushed alloca (let_binding_allocas) instead of its
    // body-defined SSA register, so the exit-block hoisted print reads a
    // dominating slot holding the last-iteration value. Body-defined SSA
    // registers do not dominate the exit block (zero-trip path) — async-ready-
    // gate repro: `produced` (briev_await result) used by the post-loop print.
    pub swan_song_locals: std::collections::HashSet<String>,
    pub pending_cleanup: Vec<Statement>,
    // 2026-07-03: Native-typed backedge values for per-field phi loops.
    // Populated by emit_memory_field_store when it computes the typed value
    // (after ensure_typed_value).  Used by emit_countable_latch to avoid
    // reloading from %State — the typed register name is substituted directly
    // as the phi backedge operand, eliminating the store→GEP→load roundtrip.
    pub pending_phi_native_backedge: HashMap<String, String>,

    // 2026-07-04: Whether the EmitPerFieldPhi hot loop body must emit stores to %State
    // for the done: block to read. When false (the common case — no post-loop
    // hoisted guards), the field stores are suppressed. The phi registers and
    // pending_phi_native_backedge carry all values forward, and the latch uses
    // the native backedge registers directly. LLVM's optimizer sees a clean
    // phi loop with zero memory traffic — no dead stores for DSE to eliminate,
    // no barriers for the vectorizer.
    //
    // Dual-path architecture:
    //   Path A (false): Zero stores in the hot loop body. The loop body
    //     is a pure register pipeline (phi → compute → latch backedge).
    //     Used when done: does not read %State (no pending_post_hoist).
    //     Enables full vectorization and ILP scheduling.
    //   Path B (true): Stores emitted as before. Required when done:
    //     reads %State via GEP+load (post-loop hoisted guards from
    //     term! -> swan_song). The stores ensure done:'s loads see
    //     the final iteration's field values.
    //
    // Both paths must be preserved when refactoring. Removing Path A
    // regresses all EmitPerFieldPhi benchmarks by N dead stores per iteration
    // (N = field count). Removing Path B breaks term! swan song
    // correctness for benchmarks that print at convergence.
    pub needs_state_stores_in_body: bool,

    /// 2026-09-24 (stateless-defn × arena): true while emitting the body of a
    /// defn whose `needs_state` verdict is false. A stateless body has NO
    /// `%state` parameter, so any codegen that would reach into `%State`
    /// (arena bump via emit_arena_alloc — concat, Alloc#/pool buffers) must
    /// fall back to @malloc/alloca instead. Set by emit_definition from its
    /// `needs_state` argument and reset to false when the body closes; every
    /// other function kind (txns, reactor_tick, main, probes) is stateful and
    /// leaves the flag false. Without this flag, emit_arena_alloc emitted
    /// `getelementptr %State, ptr %state` inside `define ... @digits_of_int(i64)`
    /// — clang: "use of undefined value '%state'" (arena_churn, 2026-09-24;
    /// root cause: stateless-defn ABI merged 2026-09-23 ignored that arena
    /// lowering introduces %state after the AST fixpoint already ran).
    pub stateless_body: bool,

    // 2026-07-04: Whether the current loop body is parallel-safe.
    // When true, emit_memory_field_store does NOT update ssa_old_*_regs
    // after & assignments — all reads continue to use the phi register
    // (old value).  This makes every computation independent of every
    // other, enabling LLVM's vectorizer to SIMD the entire body.
    //
    // Enabled for ALL bodies.  This restores the EmitInlineSsa struct-SSA behavior:
    // extractvalue from the state phi always gives old values, so all
    // computations are naturally independent.  The per-field phi loop
    // (EmitPerFieldPhi) broke this by updating ssa_old caches after each &
    // (correct per Briev semantics but creates artificial dependency
    // chains).  Parallel-safe mode restores the EmitInlineSsa independence.
    //
    // Exception: the counter field (tracked by counter_field_name) always
    // updates ssa_old_*_regs even in parallel-safe mode.  Guard conditions
    // like [count % 5000000 == 0] read the counter — they must see the
    // new value, not the old phi register.
    pub parallel_safe_body: bool,

    // 2026-07-04: Name of the loop counter field (the induction variable).
    // Set by emit_countable_main when entering the loop body.  This field
    // is exempt from parallel-safe mode — it always updates ssa_old_*_regs
    // so guard conditions like [count % N == 0] see the correct new value.
    pub counter_field_name: Option<String>,

    // 2026-07-04: State fields that guard conditions read.
    // Populated by scanning the body for Guarded statements and collecting
    // Expr::Identifier references.  These fields are exempt from parallel-
    // safe mode — they always update ssa_old_*_regs so guards see the
    // correct new values.  The counter_field_name is also implicitly exempt
    // (tracked separately as it's always the induction variable).
    // Guards containing TermBang (terminating guards) are excluded from
    // this scan — their bodies are hoisted and re-emitted post-loop, so
    // they don't need sequential updates within the loop body.
    pub parallel_safe_exempt_fields: HashSet<String>,

    // 2026-07-04: State fields that the done: block reads via
    // emit_hoisted_post_loop_prints. Populated by scanning hoisted
    // statements for Expr::Identifier references. When non-empty,
    // only these fields get stores emitted in Path B
    // (needs_state_stores_in_body=true). Empty set means "all fields
    // needed" (fallback — emit all stores).
    pub done_needs_fields: HashSet<String>,

    // 2026-07-04: Last-value temporaries (allocas) for phi commit block.
    // When the done: block reads state fields (hoisted prints), these
    // allocas store the phi's final value ONCE at loop exit (in the commit
    // block).  emit_hoisted_post_loop_prints loads from these instead of
    // from %State, eliminating per-iteration stores.  Maps field_name →
    // alloca register name.
    pub last_val_temps: HashMap<String, String>,

    // 2026-08-01 (B): the label of the block the emitter is currently writing
    // into. The countdown's guard body can end in a `when`, whose next_label
    // becomes the live block — the latch edge (br .cdl_) and the latch phis'
    // guard predecessor must use it, not `.cdg_`.
    pub cur_block: Option<String>,

    /// 2026-08-01 (E): inside a `vol let`'s RHS — state-field / Ptr loads
    /// emit `load volatile` so an MMIO address read is never cached or
    /// eliminated. Reset after the let.
    pub volatile_read: bool,
    /// 2026-08-01 (E): locals bound via `vol let x` — stores THROUGH them
    /// (`x[i] = v`, `*x = v`) emit `store volatile` (MMIO register writes).
    pub volatile_locals: std::collections::HashSet<String>,
    /// 2026-08-01 (D3): the `term <expr>` value register of a defn MEMBER body
    /// (`defn get(i: Int) -> T { term inner.data[i]; }`). emit_member_body
    /// returns it so `lst.get(0)` propagates the member's result (previously a
    /// fresh unused register — the caller bound an undefined value).
    pub member_result: Option<(String, crate::ast::Type)>,

    // 2026-07-17: Type of each last_val_temp entry. Parallel map so the
    // Identifier handler in emit_expr can return the correct Type when
    // reading a variable that was written earlier in the same body iteration.
    // Without this, let bindings (e.g. `let f0: Float = b0 * input;`) would
    // return Type::int() because f0 is not in field_index_map.
    pub last_val_types: HashMap<String, Type>,

    /// 2026-08-06 (Phase 8): closures bound by `let` in this function. A call
    /// to a closure name INLINES the body with the params bound to the arg
    /// registers; captured free variables resolve from the enclosing function
    /// scope. Because let-bound SSA registers are immutable, capture is
    /// by-value for let-bound immutables — matching the interpreter's closure
    /// semantics (Slice E). Escaping closures (stored, passed as arguments,
    /// returned) are not yet lowered — that needs fn_ptr + heap env blocks and
    /// is the documented boundary. Undo: remove the let-intercept and the
    /// emit_user_call inline branch; restore the Lambda arm's body emission.
    pub closure_lets: HashMap<String, ClosureDef>,

    // 2026-07-05: Fields participating in a body rotation pattern.
    // Forces body stores for these fields so the latch can reload them
    // via GEP, breaking circular phi chains for SCEV analysis.
    pub rotation_fields: HashSet<String>,

    // 2026-07-29: Active vector phi groups for the current countable body.
    // Populated by LlvmBackend::shape_vector_groups (mod.rs) from the frontend
    // LoopShape groups. emit_countable_main clears it — vector-phi emission is
    // deferred until the infrastructure handles all edge cases (counter.rs:236).
    pub(crate) active_vector_groups: Vec<crate::backend::llvm::vector_phi::VectorPhiGroup>,

    // 2026-07-29: Maps field_name → vector phi register name for extractelement.
    pub(crate) field_to_phi: HashMap<String, String>,

    // 2026-07-29: Maps field_name → lane index within its vector group.
    pub(crate) field_to_lane: HashMap<String, u32>,

    // 2026-07-05: Tracks the current accumulated vector value during body
    // emission for insertelement chaining.  Maps group-lane key
    // (format: "{name}-{lane_idx}") → the most recent lane value register.
    pub vector_phi_current: HashMap<String, String>,

    // Chimera tracking
    pub chimera_map: HashMap<String, ChimeraInfo>,

    // Expression hash-consing dedup cache.
    // 2026-07-01: Maps (op_string, lhs_reg, rhs_reg) → result_reg.
    // Prevents emitting the same instruction twice within a body emission scope.
    // Persists across let-bindings (not cleared between body statements) so that
    // sub-expressions like `dxe23*dxe23` that appear in multiple statements
    // (e.g., energy computation) reuse the emitted register.
    // Only caches "expensive" ops (fp ops, division) — not cheap integer add/sub.
    // Cleared at function entry alongside other caches.
    pub expr_dedup_cache: HashMap<(String, String, String), String>,

    // 2026-07-18: Allocation strategy per register name.
    // Populated by emit_alloc / emit_malloc, consulted by emit_free.
    // Keyed by the underlying SSA register (%t{N}) or alloca name.
    // Propagated through let-bindings in emit_statement.
    pub alloc_strategies: HashMap<String, AllocStrategy>,
    /// The LLVM type each register was actually emitted as, keyed by SSA name.
    ///
    /// This is the ONE width channel (2026-11-25, wave-11 S1). It holds two
    /// facts that used to live in separate maps three weeks apart, which is how
    /// they came to disagree:
    ///
    /// - 2026-10-27 (`reg_llvm_ty`): widths for values whose Briev type maps to a
    ///   fallback width — notably enum/Result state loads.
    /// - 2026-11-12 (`reg_value_ll`): widths for cast-step results. Cast lanes
    ///   stamp the Briev target type on registers whose value width differs (the
    ///   "value is i64, type says Ptr" invariant), so width adapters (`Free#`'s
    ///   handle materialization) consult this map instead of guessing from the
    ///   stamped type.
    ///
    /// SOUNDNESS RULE (issue #119, restated 2026-11-25): a register name is only
    /// meaningful within one body. Where a reset path clears this map, the clear is
    /// now belt to the epoch's braces — `WidthFact::epoch` makes a stale entry
    /// *detectable*, and `value_width_in_current_epoch` makes it *ignored*. Clearing
    /// alone is the discipline that failed at five call sites in a row.
    ///
    /// Do not read it to answer "is this value a pointer?" — ask the Briev type.
    /// A `"ptr"` entry here means "this *form* was emitted as a pointer", not
    /// "this value is pointer-like". See `pointer_from_handle`.
    pub value_llvm_ty: WidthChannel,

    // 2026-07-18: Fat pointer provenance — base, offset, remaining registers.
    // Keyed by the fat pointer register name. Populated by emit_expr when
    // taking address-of (&s, &s[i], &buf[i]) and by Alloc#/Malloc#.
    // Consulted by Length# (reads remaining), Index# (adjusts offset/remaining),
    // and Deref# (bounds check against remaining).
    pub fat_ptrs: HashMap<String, (String, String, String)>,

    /// 2026-10-20 (pointer provenance): one canonical `ptr` SSA value per
    /// pointer-shaped i64 register. Raw `Ptr<T>` accesses used to emit a fresh
    /// `inttoptr` per load/store; two independent conversions of the same
    /// address carry no shared provenance, so BasicAA could hoist a load across
    /// a store under -O3 LTO. Reusing the first conversion gives every access
    /// through the same i64 SSA value one alias identity, with zero runtime
    /// cost. Keyed by the i64 register name (SSA names are unique), value is the
    /// `ptr` register. Never invalidated: the i64 SSA name is immutable; a
    /// reassigned pointer gets a new name.
    pub canonical_ptrs: HashMap<String, String>,

    /// 2026-10-20 (pointer provenance): `%State` Ptr fields are loaded through
    /// one cached (i64, ptr) pair per field index while no store to that field
    /// intervenes. The old emission loaded the field afresh at every access,
    /// producing distinct i64 SSA values and therefore distinct canonical
    /// pointers. Invalidate on `store_field_type`.
    pub state_ptr_cache: HashMap<usize, (String, String)>,

    /// PE-2 second consumer: scalar state-field loads kept in SSA across a
    /// direct call whose settled effect summary proves it cannot read, write
    /// or escape the field. Every entry is opaque to dominance after control
    /// flow; the emitter clears the whole map at a branch/loop boundary and
    /// removes one field on a direct store. See
    /// docs/architecture/backend-contracts.md (PE-2 memory contracts).
    pub state_value_cache: HashMap<usize, (String, Type)>,
    /// False while an emission engine owns a multi-block CFG (loop engines,
    /// SSA main, callable folds). Those engines clear at their own boundaries
    /// and must not carry a scalar load across their internal merges.
    pub state_value_cache_enabled: bool,
}

pub(crate) use crate::backend::llvm::type_encoding::{BOXED_WORD, GEP_INDEX_WORD, slice_llvm_type};

impl FunctionContext {
    /// Generate a unique SSA register name: %tN
    /// Start a new SSA register namespace for a function body.
    ///
    /// 2026-11-17 (issue #119): `gen_reg()` derives `%t{n}` from `txn_counter`,
    /// so every map keyed by register NAME must reset with it. `value_llvm_ty`
    /// did not, and that leak was a false claim about width: `iter_chain_loop`
    /// (`lib/std/iterator.bv`) starts again at `%t0` while the map still held
    /// `%t61 = ptr` from the previous body — so `canonical_ptr` passed an i64
    /// handle through un-converted and the element GEP emitted
    /// `getelementptr i64, ptr %t61`, invalid IR (`c_driver_node`:
    /// `'%t61' defined with type 'i64' but expected 'ptr'`). A register name is
    /// only meaningful within one body, so the width channel resets with it.
    ///
    /// 2026-11-25 (wasm32 supported-target plan, P1): the 2026-11-17 fix above
    /// was applied to ONE of the reset paths. Eleven other sites zeroed
    /// `txn_counter` inline, and each of them orphaned the width channel — which
    /// is how the same bug came back as #163, #164, and again inside wave-11 S2
    /// (`store ptr %t11` where `%t11 = trunc i64 %t10 to i32`). A namespace
    /// restart and a channel restart are one event, so there is now one
    /// function that performs it and no site may zero the counter directly.
    /// Pinned by `no_path_resets_the_namespace_without_the_channel`.
    pub fn reset_register_names(&mut self) {
        self.txn_counter = 0;
        self.begin_epoch();
        self.value_llvm_ty.clear();
        self.narrowed_slots.clear();
    }

    /// Invalidate every cached scalar state load. Called at any point where
    /// an SSA register from an earlier block may no longer dominate or a
    /// memory write could reach an unknown field.
    pub fn invalidate_state_value_cache(&mut self) {
        self.state_value_cache.clear();
    }

    /// Invalidate one state field after a direct store or a summary-proven
    /// write/read by a direct callee.
    pub fn invalidate_state_value_field(&mut self, idx: usize) {
        self.state_value_cache.remove(&idx);
    }

    /// Suspend scalar state-load reuse for a multi-block engine and return
    /// the previous setting for restoration at the function boundary.
    pub fn suspend_state_value_cache(&mut self) -> bool {
        let previous = self.state_value_cache_enabled;
        self.state_value_cache_enabled = false;
        self.state_value_cache.clear();
        previous
    }

    pub fn restore_state_value_cache(&mut self, previous: bool) {
        self.state_value_cache_enabled = previous;
        self.state_value_cache.clear();
    }

    /// Restart the register NAMES without ending the body.
    ///
    /// 2026-11-25 (P1): five emitters outline a body into the same buffer and
    /// restart `txn_counter` there while deliberately keeping `within_counter` —
    /// the `within` block numbering continues across them. Collapsing those into
    /// `begin_function` was not semantics-preserving: renumbering `within` moved
    /// register names, and `unicode_search_smoke` promptly emitted a `trunc i64`
    /// of a 32-bit register on wasm32. So the narrow reset exists, is named, and
    /// is the one to reach for unless the body genuinely ended.
    ///
    /// Neither reset touches the representation channel — see `begin_function`.
    pub fn restart_register_names(&mut self) {
        self.txn_counter = 0;
        self.begin_epoch();
        self.narrowed_slots.clear();
    }

    /// Start a new body epoch. Called ONLY by the paths that restart register
    /// names, because those are the paths that make a name mean something else.
    /// Public form for the body emitters (emit_definition / emit_callable_txn)
    /// that own a function boundary but do not run begin_function.
    pub(crate) fn begin_epoch_public(&mut self) {
        self.begin_epoch();
    }

    fn begin_epoch(&mut self) {
        self.value_llvm_ty.start_epoch();
        self.state_value_cache.clear();
    }

    /// Install the enclosing callable's numeric licence in both the current
    /// licence and the inheritance base used by nested foreach loops.
    pub fn set_callable_float_licence(&mut self, licence: FloatLicence) {
        self.float_licence = licence;
        self.callable_float_licence = licence;
    }

    /// Reset function state for a body boundary: the register counter, the
    /// `within` counter, all per-function local/lowering caches, and the body
    /// epoch move together.
    ///
    /// 2026-11-29: a FUNCTION boundary also clears the width channel. A register
    /// name is reused at every function, so a fact recorded by a previous
    /// function is not a fact about this body's value — a stale `ptr` fact made
    /// `adapt_to_i64` emit `ptrtoint ptr %t6` on an i64 literal (invalid IR,
    /// `obj_globals`, `router.rbv`). The mid-body `restart_register_names` does
    /// NOT clear: an outlined body emitted into the same buffer keeps the facts
    /// its earlier registers still carry (the slice/handle records the wasm32
    /// sweep depends on).
    pub fn begin_function(&mut self) {
        self.state_value_cache_enabled = true;
        self.txn_counter = 0;
        self.within_counter = 0;
        // SPEC §2.4: the precise default licenses nothing. A callable that
        // declares `approx` re-licenses its own float arithmetic below.
        self.float_licence = FloatLicence::Precise;
        self.callable_float_licence = FloatLicence::Precise;
        // A function boundary is also a local-binding boundary: every emitter
        // that starts a new LLVM function gets the same clean slate, so no
        // map keyed by `%tN` can leak into the next body (GAP-09).
        self.clear_locals();
        self.begin_epoch();
    }

    /// Record the LLVM type a register was emitted as. The single writer for
    /// the width channel — call this instead of touching `value_llvm_ty`.
    pub fn record_value_width(&mut self, reg: impl Into<String>, llvm_ty: impl Into<String>) {
        // TEMP: 2026-11-28 daily_use_smoke — names who records i1/i8 on a reg
        // (the match-Bool comparator picks it up). Remove with the regression.
        let reg_s: String = reg.into();
        let ty_s: String = llvm_ty.into();
        if (ty_s == "i1" || ty_s == "i8") && std::env::var("BRIEV_REC_DEBUG").is_ok() {
            eprintln!("[rec] {} = {}", reg_s, ty_s);
        }
        self.value_llvm_ty.insert(reg_s, ty_s);
    }

    /// Snapshot the emitted-width facts recorded in the current body epoch.
    ///
    /// 2026-12-19 (#314): a definition's parameter prologue records explicit
    /// position-derived handles such as `%ac0` (i64 on every target) and those
    /// values remain live in the body. The body's register-namespace restart
    /// starts a new epoch, so the caller carries this snapshot across it.
    /// Only current-epoch facts are returned; older bodies are already retired.
    /// Undo: delete this method and its restore after the restart in
    /// `emit_definition` once parameter facts travel with the value itself.
    pub fn snapshot_current_widths(&self) -> Vec<(String, String)> {
        let epoch = self.value_llvm_ty.epoch();
        self.value_llvm_ty
            .iter_sorted()
            .into_iter()
            .filter(|(_, fact)| fact.epoch == epoch)
            .map(|(reg, fact)| (reg.clone(), fact.llvm_ty.clone()))
            .collect()
    }

    /// Re-record width facts captured by `snapshot_current_widths` in the
    /// current epoch. This keeps live parameter values represented as what
    /// they actually emitted after a mid-body register-name restart.
    ///
    /// 2026-12-19 (#314): without this, `pointer_from_handle` sees no fact for
    /// `%ac0` and falls back to the target word (i32 on wasm32), emitting
    /// `inttoptr i32 %ac0` over an i64 handle. Undo with the snapshot method.
    pub fn restore_current_widths(&mut self, facts: Vec<(String, String)>) {
        for (reg, width) in facts {
            self.record_value_width(reg, width);
        }
    }

    /// The recorded width for `reg`, current epoch only.
    ///
    /// 2026-11-25 (stage C): the flip. The harvest drops facts at every `define`,
    /// every counter restart starts an epoch — so a fact in the channel is either
    /// this body's or does not exist. The migration-era distinction between the
    /// two readers is gone.
    pub fn value_width(&self, reg: &str) -> Option<&str> {
        self.value_llvm_ty.get_current(reg).map(String::as_str)
    }
    /// The full fact (width + epoch) for , for tests and diagnostics.
    pub fn value_width_fact(&self, reg: &str) -> Option<crate::backend::llvm::context::WidthFact> {
        self.value_llvm_ty.fact(reg).cloned()
    }

    /// The recorded width for `reg`, if THIS body recorded it. Same answer as
    /// `value_width` since stage C; kept as the self-documenting name.
    pub fn value_width_in_current_epoch(&self, reg: &str) -> Option<&str> {
        self.value_llvm_ty.get_current(reg).map(String::as_str)
    }

    /// The width the backend has always used for a handle whose own width is
    /// UNKNOWN — `i64`, on every triple.
    ///
    /// This is a historical convention, not a target fact: boxed handles are i64 in
    /// the documented representation (2026-10-06), even where the pointer is 32 bits.
    /// It lives here rather than at an emission site so there is exactly one place to
    /// change if the representation ever becomes target-parametric, and so emitters
    /// ask a question instead of writing a literal.
    pub fn handle_int_ty() -> &'static str {
        BOXED_WORD
    }

    pub fn gen_reg(&mut self) -> String {
        let n = self.txn_counter;
        self.txn_counter += 1;
        format!("%t{}", n)
    }

    /// Start a generated function at the current end of its module.
    pub(super) fn for_appended_definition(module: &str) -> Self {
        let mut fun = Self::new();
        fun.harvest_state = crate::ir_verify::HarvestState::before_definition(module);
        fun
    }

    pub fn new() -> Self {
        FunctionContext {
            plain_ptr: None,
            effect_carry: false,
            volatile_raw_ptr_params: false,
            enum_inline_slots: HashMap::new(),
            enum_register_reprs: HashMap::new(),
            enum_construct_slot: None,
            enum_out_slot: None,
            enum_out_type: None,
            object_out_slot: None,
            object_out_type: None,
            enum_return_context: false,
            enum_out_busy: false,
            object_return_context: false,
            expected_enum_type: None,
            expected_struct_type: None,
            item_return_type: None,
            sret_call_slots: HashMap::new(),
            sret_entry_slots: HashMap::new(),
            sret_entry_next: HashMap::new(),
            sret_call_slot: None,
            object_sret_call_slot: None,
            destination_owner: None,
            hoisted_sret_params: HashMap::new(),
            pending_float_width: None,
            tail_loop_fn: None,
            tail_loop_header: None,
            tail_param_slots: Vec::new(),
            tail_loop_backedge: false,
            carrier_params: HashMap::new(),
            tail_owned_slots: Vec::new(),
            current_loop_engine: None,
            txn_counter: 0,
            within_counter: 0,
            arena_counter: 0,
            let_bindings: HashMap::new(),
            let_binding_types: HashMap::new(),
            let_original_types: HashMap::new(),
            let_binding_allocas: HashSet::new(),
            narrowed_slots: HashMap::new(),
            native_parameter_slots: HashSet::new(),
            guard_bindings: Default::default(),
            reassigned_lets: HashMap::new(),
            boxed_scalar_regs: HashSet::new(),
            task_handle_regs: HashSet::new(),
            task_handle_names: HashSet::new(),
            pending_consumes: Vec::new(),
            struct_literal_allocas: HashMap::new(),
            pending_struct_allocas: Vec::new(),
            defer_struct_allocas: false,
            match_arm_return_struct: false,
            self_binding: None,
            current_dyn_collection: None,
            dyn_boxed_bindings: std::collections::HashMap::new(),
            self_prefix: None,
            foreach_break_labels: Vec::new(),
            reg_float_cache: HashMap::new(),
            reg_type_cache: HashMap::new(),
            ssa_old_int_regs: HashMap::new(),
            ssa_old_float_regs: HashMap::new(),
            pending_phi_backedge: HashMap::new(),
            phi_field_regs: HashMap::new(),
            backedge_field_regs: HashMap::new(),
            used_phi_loop: false,
            phi_induction_reg: None,
            loop_exit_label: None,
            terminated: false,
            is_task_segment: false,
            txn_name: String::new(),
            float_licence: FloatLicence::Precise,
            callable_float_licence: FloatLicence::Precise,
            returns_i64: false,
            fn_ret_ty: "void".to_string(),
            main_body: false,
            in_callable_txn: false,
            in_inline_member: false,
            inline_member_exit: None,
            last_expr_reg: None,
            last_expr_ty: None,
            callable_txn_result: None,
            callable_txn_post_label: None,
            convergence_target: None,
            defer_bodies: Vec::new(),
            void_txn_abort_label: None,
            item_post: None,
            counted_txn_term_publication: false,
            ssa_state_reg: None,
            param_slots: HashMap::new(),
            state_reg_name: "%state".to_string(),
            arena_slots: None,
            field_prealloc_info: HashMap::new(),
            is_static_bound: false,
            pending_post_hoist: Vec::new(),
            swan_song_locals: std::collections::HashSet::new(),
            pending_cleanup: Vec::new(),
            pending_phi_native_backedge: HashMap::new(),
            // 2026-07-21: Default false enables Path A (zero memory traffic).
            // Set to true by dispatch when phi-capped fields need %State stores,
            // or by emit_countable_main when post-loop hoisted prints exist.
            needs_state_stores_in_body: false,
            stateless_body: false,
            parallel_safe_body: true,
            counter_field_name: None,
            parallel_safe_exempt_fields: HashSet::new(),
            done_needs_fields: HashSet::new(),
            last_val_temps: HashMap::new(),
            cur_block: None,
            volatile_read: false,
            volatile_locals: std::collections::HashSet::new(),
            member_result: None,
            last_val_types: HashMap::new(),
            closure_lets: HashMap::new(),
            rotation_fields: HashSet::new(),
            active_vector_groups: Vec::new(),
            field_to_phi: HashMap::new(),
            field_to_lane: HashMap::new(),
            vector_phi_current: HashMap::new(),

            chimera_map: HashMap::new(),
            expr_dedup_cache: HashMap::new(),
            alloc_strategies: HashMap::new(),
            value_llvm_ty: WidthChannel::default(),
            harvest_state: crate::ir_verify::HarvestState::new(),
            fat_ptrs: HashMap::new(),
            canonical_ptrs: HashMap::new(),
            state_ptr_cache: HashMap::new(),
            state_value_cache: HashMap::new(),
            state_value_cache_enabled: true,
        }
    }

    /// Generate a unique SSA register name within this function.
    /// This is the SOLE source of register names — never use format!("%t{}", counter)
    /// outside this method. Guarantees no duplicate `%t{N}` definitions.
    pub fn next_reg(&mut self) -> String {
        let r = format!("%t{}", self.txn_counter);
        self.txn_counter += 1;
        r
    }

    /// Generate a unique label name within this function.
    pub fn next_label(&mut self, prefix: &str) -> String {
        let l = format!("{}_{}", prefix, self.txn_counter);
        self.txn_counter += 1;
        l
    }

    /// Generate a unique register with a custom prefix (for non-%t{N} names).
    /// Used by type-conversion helpers and specialized intrinsic emitters.
    pub fn next_reg_with_prefix(&mut self, prefix: &str) -> String {
        let r = format!("%{}{}", prefix, self.txn_counter);
        self.txn_counter += 1;
        r
    }

    /// 2026-10-22: binding resets must also drop native parameter-slot metadata;
    /// register names are reused by subsequent functions and outlined bodies.
    pub fn clear_local_bindings(&mut self) {
        self.let_bindings.clear();
        self.native_parameter_slots.clear();
    }

    /// Clear all per-function binding, local, and lowering state.
    ///
    /// Called at true function/body boundaries and at the emission-pass
    /// boundary where the same body is replayed.  Every map keyed by a
    /// per-function register name or local binding must be cleared here:
    /// register numbering restarts at `%t0`, so a stale `let_binding_allocas`
    /// entry makes the next function read a call result through `load ptr`
    /// (GAP-09).  Module/context fields (txn_name, destination_owner,
    /// item_post, float licences, state_reg_name) are owned by the caller and
    /// are deliberately preserved.
    pub fn clear_locals(&mut self) {
        self.current_loop_engine = None;
        self.counted_txn_term_publication = false;
        self.clear_local_bindings();
        self.param_slots.clear();
        self.ssa_state_reg = None;
        self.arena_slots = None;
        self.field_prealloc_info.clear();
        self.in_callable_txn = false;
        self.in_inline_member = false;
        self.inline_member_exit = None;
        self.main_body = false;
        self.reassigned_lets.clear();
        self.let_binding_types.clear();
        self.let_original_types.clear();
        self.boxed_scalar_regs.clear();
        self.value_llvm_ty.clear();
        self.state_value_cache.clear();
        self.task_handle_regs.clear();
        self.task_handle_names.clear();
        self.is_task_segment = false;
        self.plain_ptr = None;
        self.effect_carry = false;
        self.volatile_raw_ptr_params = false;
        self.match_arm_return_struct = false;
        self.self_binding = None;
        self.current_dyn_collection = None;
        self.dyn_boxed_bindings.clear();
        self.self_prefix = None;
        self.enum_inline_slots.clear();
        self.enum_construct_slot = None;
        self.enum_out_slot = None;
        self.enum_out_type = None;
        self.object_out_slot = None;
        self.object_out_type = None;
        self.object_return_context = false;
        self.object_sret_call_slot = None;
        self.enum_return_context = false;
        self.enum_out_busy = false;
        self.expected_enum_type = None;
        self.expected_struct_type = None;
        self.item_return_type = None;
        self.sret_call_slots.clear();
        self.sret_entry_slots.clear();
        self.sret_entry_next.clear();
        self.sret_call_slot = None;
        self.hoisted_sret_params.clear();
        self.tail_loop_fn = None;
        self.tail_loop_header = None;
        self.tail_param_slots.clear();
        self.tail_loop_backedge = false;
        self.carrier_params.clear();
        self.tail_owned_slots.clear();
        self.pending_consumes.clear();
        self.let_binding_allocas.clear();
        self.narrowed_slots.clear();
        self.struct_literal_allocas.clear();
        self.pending_struct_allocas.clear();
        self.defer_struct_allocas = false;
        self.foreach_break_labels.clear();
        self.defer_bodies.clear();
        self.pending_post_hoist.clear();
        self.swan_song_locals.clear();
        self.needs_state_stores_in_body = false;
        self.parallel_safe_body = false;
        self.counter_field_name = None;
        self.parallel_safe_exempt_fields.clear();
        self.done_needs_fields.clear();
        self.pending_phi_native_backedge.clear();
        self.volatile_read = false;
        self.volatile_locals.clear();
        self.member_result = None;
        self.closure_lets.clear();
        self.rotation_fields.clear();
        self.active_vector_groups.clear();
        self.field_to_phi.clear();
        self.field_to_lane.clear();
        self.vector_phi_current.clear();
        self.chimera_map.clear();
        self.expr_dedup_cache.clear();
        self.alloc_strategies.clear();
        self.ssa_old_int_regs.clear();
        self.ssa_old_float_regs.clear();
        self.pending_phi_backedge.clear();
        self.phi_field_regs.clear();
        self.backedge_field_regs.clear();
        self.used_phi_loop = false;
        self.loop_exit_label = None;
        self.phi_induction_reg = None;
        self.fat_ptrs.clear();
        self.pending_cleanup.clear();
        self.pending_float_width = None;
        self.last_expr_reg = None;
        self.last_expr_ty = None;
        self.callable_txn_result = None;
        self.callable_txn_post_label = None;
        self.convergence_target = None;
        self.void_txn_abort_label = None;
        self.reg_float_cache.clear();
        self.reg_type_cache.clear();
        // 2026-08-18 (Phase E, BUGS.md SSA-main destructure): last_val_temps
        // is a PER-ITERATION "just written" cache — it must not survive an
        // emission-pass boundary. The alwaysinline @txn_go pass and the
        // SSA-main replay emit the SAME node body; a stale entry (e.g. a
        // foreach item name) made the replay's `let (k, v) = e` destructure
        // resolve `k` to a register owned by a LATER statement of the FIRST
        // pass (undefined forward reference → wrong hash probes). Clearing
        // here isolates the passes.
        self.last_val_temps.clear();
        self.last_val_types.clear();
        self.value_llvm_ty.clear();
        // 2026-10-20 (pointer provenance): canonical conversions are keyed by
        // per-function SSA names and state-field cache entries; they must not
        // leak across an emission pass or function.
        self.canonical_ptrs.clear();
        self.state_ptr_cache.clear();
        self.state_value_cache.clear();
        self.enum_register_reprs.clear();
    }

    /// Record that a register carries a concrete enum value.
    /// Groundwork for the enum value model; no emitter consumes it yet.
    pub fn set_enum_register_repr(
        &mut self,
        register: &str,
        repr: crate::analysis::enum_layout::EnumValueRepr,
    ) {
        self.enum_register_reprs.insert(register.to_string(), repr);
    }

    pub fn enum_register_repr(
        &self,
        register: &str,
    ) -> Option<crate::analysis::enum_layout::EnumValueRepr> {
        self.enum_register_reprs.get(register).copied()
    }

    /// Reset function state for a new function (keeps txn_counter if needed).
    pub fn reset(&mut self) {
        self.begin_function();
        self.clear_locals();
        self.terminated = false;
        self.returns_i64 = false;
        self.fn_ret_ty = "void".to_string();
        self.main_body = false;
        self.in_callable_txn = false;
        self.in_inline_member = false;
        self.inline_member_exit = None;
        self.callable_txn_result = None;
        self.callable_txn_post_label = None;
        self.convergence_target = None;
        self.void_txn_abort_label = None;
        self.item_post = None;
        self.loop_exit_label = None;
        self.phi_induction_reg = None;
        self.arena_slots = None;
        self.field_prealloc_info.clear();
        self.pending_cleanup.clear();
        self.chimera_map.clear();
        // 2026-10-20 (pointer provenance): caches are per-function SSA names.
        self.canonical_ptrs.clear();
        self.state_ptr_cache.clear();
        self.state_value_cache.clear();
    }
}

// ── BlockContext ──────────────────────────────────────────────────────
//
// Per-basic-block lightweight context. Primarily tracks the current block
// label. In the future, this may track transient allocations that should
// be freed at block exit.
#[derive(Debug, Clone)]
pub struct BlockContext {
    pub label: String,
}

impl BlockContext {
    pub fn new(label: &str) -> Self {
        BlockContext {
            label: label.to_string(),
        }
    }

    pub fn entry() -> Self {
        BlockContext {
            label: "entry".to_string(),
        }
    }
}

// ── Function Guard ────────────────────────────────────────────────────
//
// Saves a FunctionContext snapshot for later restoration.
// Unlike the RAII pattern (which creates borrow-checker conflicts because
// it holds &mut FunctionContext while the caller also needs &mut self.fun),
// this guard is explicitly restored via restore().
//
// This is still safer than the original 7-field save/restore pattern because
// it snapshots ALL fields — adding new FunctionContext fields automatically
// protects them without editing the save/restore code.
//
// Usage:
//   let guard = FunctionGuard::new(&self.fun);
//   self.fun.terminated = false;
//   // ... modify self.fun extensively ...
//   guard.restore(&mut self.fun);
pub struct FunctionGuard {
    saved: FunctionContext,
}

impl FunctionGuard {
    pub fn new(fun: &FunctionContext) -> Self {
        FunctionGuard { saved: fun.clone() }
    }

    /// Restore the FunctionContext to the state captured at construction time.
    /// Call this after the inline body has been emitted.
    pub fn restore(self, fun: &mut FunctionContext) {
        *fun = self.saved;
    }

    // 2026-07-01: Restore all state EXCEPT SSA register counters.
    //
    // When inlining multiple txn bodies into the same function (e.g., in
    // emit_reactor's emit_inline_txn_body), restore() rewinds txn_counter
    // and arena_counter to the pre-body snapshot value. The second body then
    // emits identical register names (%dab263, %t7, etc.), causing "multiple
    // definition of local value" errors from opt.
    //
    // This variant preserves the monotonic counter invariants documented on
    // txn_counter ("NEVER rewound — prevents %t{N} collisions") and
    // arena_counter, while still restoring all other state (local bindings,
    // caches, phi state, flags).
    //
    // Trade-off: Register numbers grow monotonically across the full function
    // (~0.1% longer names at scale). No functional impact — LLVM normalizes
    // register names in its own passes.
    pub fn restore_preserve_counters(self, fun: &mut FunctionContext) {
        let txn_ct = fun.txn_counter;
        let arena_ct = fun.arena_counter;
        let within_ct = fun.within_counter;
        // 2026-11-25 (wave-11 S1): the width channel is monotonic for the same
        // reason the counters are — register names only ever move FORWARD in this
        // function, so a record written inside the inlined body stays accurate and
        // discarding it (which `*fun = self.saved` did) would silently downgrade a
        // known width to "derive from the type" on the way out.
        let widths = std::mem::take(&mut fun.value_llvm_ty);
        *fun = self.saved;
        fun.value_llvm_ty = widths;
        fun.txn_counter = txn_ct;
        fun.arena_counter = arena_ct;
        fun.within_counter = within_ct;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_compiler_context_default_triple() {
        let ctx = CompilerContext::new();
        assert_eq!(ctx.target_triple, "x86_64-unknown-linux-gnu");
        assert_eq!(ctx.int_bits, 64);
        assert_eq!(ctx.pointer_bytes(), 8);
    }

    #[test]
    fn test_compiler_context_wasm_data_layout() {
        let wasm_dl = "e-m:e-p:32:32-p10:8:8-p20:8:8-i64:64-n32:64-S128-ni:1:10:20".to_string();
        assert_eq!(CompilerContext::parse_pointer_width(&wasm_dl), 32);
        assert_eq!(
            CompilerContext::parse_pointer_width(
                &"e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
            ),
            64
        );
    }
}
