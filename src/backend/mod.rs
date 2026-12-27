pub mod assembler;
pub mod bad;
pub(crate) mod bld;

// The counsel contract layer: inert identity attributes, checked by counsel-check.
use counsel::pre;
pub mod capabilities;
pub mod circt;
pub mod electronics;
pub mod gpu_lowering;
/// Restricted contract export. `examples/lean_export.rs` links this module, so
/// dropping the declaration breaks every all-target build.
pub mod lean;
pub mod llvm;
pub mod metadata;
pub mod normalizer;
pub mod ptx;
pub mod register_types;
pub mod spirv;
pub mod vm;
pub mod webstack;

use crate::analysis::call_graph::CallGraph;
use crate::analysis::dataflow::DataflowError;
use crate::analysis::dependency_graph::DependencyGraph;
use crate::analysis::loop_shape::LoopShape;
use crate::analysis::range::ParameterRanges;
use crate::analysis::transition_graph::ReactorTransitionGraph;
use crate::ast::{Annotation, Definition, Expr, Statement, TopLevel, Transaction};
use crate::hir::region::RegionAnalyzer;
use std::collections::HashMap;

/// Intent: Container for all shared analysis results that backends can consume.
/// Backends check `optimize_mode` to decide whether to use optimized paths
/// (pre-scheduled DAG emission) or fall back to full idiomatic codegen.
pub struct AnalysisResults {
    pub(crate) overwrite_loops: crate::analysis::reclamation::overwrite_loop::Plan,
    pub reclamation: crate::analysis::reclamation::ReclamationPlan,
    /// PE-4: heap allocation sites proven explicitly reclaimed on every
    /// normal path. Consumed by LLVM allocation emission to omit the
    /// per-allocation adoption record without removing the source `Free#`.
    pub allocation_lifetimes: crate::hir::allocation_lifetime::AllocationLifetimePlan,
    /// HIR tuple allocations proven unreachable from every frame-exit and
    /// external root. Consumed by LLVM tuple materialization; empty means the
    /// conservative heap path for every tuple.
    pub tuple_placements: crate::hir::reclamation::TuplePlacementPlan,
    /// PE-4 W1: typed HIR frame-inheriting allocation facts, keyed by owner
    /// DefId and allocation NodeId. The LLVM frame placement consumer reads
    /// `is_proven_empty`; the name-indexed `ReclamationPlan.frame_elided` is
    /// the AST parity adapter.
    pub region_frames: crate::hir::reclamation::RegionFrameFacts,
    pub call_graph: CallGraph,
    pub param_ranges: ParameterRanges,
    pub fusable_pairs: Vec<(String, String)>,
    pub dataflow_errors: Vec<DataflowError>,
    pub optimize_mode: bool,
    pub transition_graph: ReactorTransitionGraph,
    pub web_commit_writes: HashMap<String, std::collections::HashSet<String>>,
    pub region_analyzer: RegionAnalyzer,
    pub dependency_graph: DependencyGraph,
    // 2026-07-31: Frontend-driven dispatch (Phase 1). Per-txn structural loop
    // shapes and swan-song hoists computed once, consumed by the LLVM backend
    // instead of re-deriving them with body re-walks. See
    // docs/plans/2026-07-31-frontend-driven-dispatch.md §6.
    pub loop_shapes: HashMap<String, LoopShape>,
    /// PE-3: canonical loop descriptor built once from the final HIR fact
    /// layer. Backend countdown and accel CPU lowering consume this view;
    /// `loop_shapes` remains the parity control.
    pub loop_descriptors: HashMap<String, crate::hir::LoopDescriptor>,
    pub swan_songs: HashMap<String, (Vec<Statement>, Vec<Vec<Statement>>)>,
    // 2026-07-31: Phase 2 measurement passes (plan §7). Computed once in the
    // frontend, consumed by the LLVM backend instead of re-walking bodies:
    //   density           — float computation density for the #11 → #0 downgrade
    //   modulo_partition  — `count % K == N` dispatch detection
    //   has_unguarded_ffi — reactive txns with top-level unguarded FFI
    //   inline_decisions  — callable-txn alwaysinline decision (weighted cost)
    pub density: HashMap<String, crate::analysis::density::ComputeDensity>,
    pub modulo_partition: Option<crate::analysis::modulo_partition::ModuloPartition>,
    // 2026-09-02 (plan 2026-09-02-image-and-dehashtag, revised): image
    // storage plans per txn — the frontend's storage-strategy decision for
    // texel-formatted write buffers. Consumed by the SPIR-V backend
    // (binding partition + OpTypeImage + OpImageWrite) and the runtime
    // (VkImage materialization). Empty = plain SSBOs everywhere.
    pub image_storage: HashMap<String, Vec<crate::analysis::image_storage::ImageStoragePlan>>,
    pub has_unguarded_ffi: std::collections::HashSet<String>,
    pub inline_decisions: HashMap<String, crate::analysis::inline_cost::InlineDecision>,
    // 2026-10-16 (cpp-vs-briev P2, flaw 2): the reactive node-txn auto-inline
    // decision (weighted cost, `node_inline_weight_threshold`) — the backend's
    // alwaysinline fallback consumes this instead of always inlining acyclic
    // node bodies.
    pub node_inline_decisions: HashMap<String, crate::analysis::inline_cost::InlineDecision>,
    // 2026-07-31: Batch-loop decomposition (plan 2026-07-31-regain-kalman-float-
    // math-parity §5, Fix 2) — the io boundary interval derived from the guard
    // precondition; consumed by countdown dispatch and carry eligibility.
    pub batch_shapes: HashMap<String, crate::analysis::batch_shape::BatchShape>,
    // 2026-08-01 (D2): garbage scheduling — the frontend-computed proof of
    // each heap-backed state field's reactor-ordered last consumer, consumed
    // by the backend to emit a `Free#` exactly after that transaction's body.
    // See docs/plans/2026-08-01-global-lifetime-design.md.
    pub global_lifetime: crate::analysis::global_lifetime::GlobalLifetime,
    // 2026-08-04 (out-observability plan): the names whose CALLS (defn/node/
    // txn marked `out`) or whose READS/WRITES (`out`/`vol`-marked lets) are
    // liveness roots. The backend consumes this set (frontend-driven) so calls
    // to `out` functions survive DCE and block pure-loop folding — the
    // stdlib-side twin of the intrinsic `observable: true` flag. Direct-only:
    // a pure function calling an `out` function is not itself pinned.
    pub observable_names: std::collections::HashSet<String>,
    // 2026-08-15 (coll grow-on-full): (txn, coll_obj_type) pairs whose coll
    // length provably stays below capacity across the txn's firing sequence —
    // the grow guard is dead and the backend strips it from the inlined push.
    // See docs/plans/2026-08-15-coll-loop-guard-elimination.md.
    pub coll_safe_txns: std::collections::HashSet<(String, String)>,
    // 2026-08-16 (three-track Phase 2): (txn, coll_name) -> intra-firing peak
    // for LOCAL colls whose peak exceeds the default cap. The backend emits a
    // single `EnsureCap#(q, peak)` at the coll's construction (let site) and
    // strips the per-push grow guard (dead once cap == peak). Per coll NAME
    // (not base): two local `Q`s in one txn must not share a strip.
    pub coll_pregrow: std::collections::HashMap<(String, String), i64>,
    // 2026-11-15 (thread-assignment plan): the `on thread <N>` plan — worker
    // count plus per-worker node lists. Empty (worker_count == 0) means no
    // pins were declared and the backend emits the ordinary single-worker
    // reactor. Computed once in the frontend, consumed by the LLVM dispatch.
    pub thread_plan: crate::analysis::thread_plan::ThreadPlan,
    // 2026-08-06 (accel plan): module-level `attr` metadata (SPEC §8.9) merged
    // from TopLevel::ModuleMetadata nodes, last binding wins per key. Any
    // backend or plugin may consume it; the `accel` key gates the GPU
    // offload analysis (src/analysis/accel.rs).
    pub module_metadata: HashMap<String, crate::ast::PropertyValue>,
    // 2026-08-06 (accel plan): per-txn GPU-deferral analysis (SPEC §9.7) —
    // policy, eligibility proof, kernel shape, and decision. Computed once in
    // the frontend, consumed by the LLVM backend as a deterministic switch.
    pub accel: HashMap<String, crate::analysis::accel::AccelEntry>,
    // 2026-09-14 (gpu_schedule Phase 1, plan 2026-09-14-gpu-schedule-pass):
    // the node read/write-set DAG — producer-before-consumer topological
    // order + independence proofs for the GPU runner's dispatch. Computed
    // once in the frontend, consumed by the runner emitter (frontend-driven
    // dispatch; the backend never re-derives).
    pub gpu_schedule: crate::analysis::gpu_schedule::GpuSchedule,
    // 2026-09-11 (Part C, Electronics Briev): contract-inferred netlist —
    // components, union-find nets from precondition pin equalities, dangling
    // diagnostics. Default (non-electronics) for every other backend; the
    // KiCad backend CONSUMES this, never re-derives.
    pub electronics: crate::analysis::electronics::ElectronicsNetlist,
    /// 2026-08-07 (object instance pools): the proven maximum live instances
    /// per obj base — the member column sizes. Predictably inexhaustible:
    /// no runtime exhaustion path exists (the analysis rejects unprovable
    /// spawn counts).
    pub spawn_pools: HashMap<String, usize>,
    /// 2026-08-07 (object instance pools): bases whose spawn count is bounded
    /// by a RUNTIME value — their member columns are runtime-sized heap
    /// buffers (dependent capacity, SPEC §16.6).
    pub dependent_pools:
        std::collections::HashMap<String, Vec<crate::analysis::spawn_pool::DependentTerm>>,
    /// 2026-08-09 (Phase 5): storage class of non-pooled spawn bases — `box`
    /// (per-instance-heap) or `spill` (growable buffer). The backend skips the
    /// static `[capacity x T]` column for these.
    pub spawn_storage: std::collections::HashMap<String, crate::ast::SpawnStorage>,
    /// 2026-08-26 (async Phase C, plan 2026-08-26-async-phase-c-segmented-
    /// lowering.md): spawned callables' bodies split at cancellation points,
    /// computed once here and consumed by the LLVM backend's segment-function
    /// emission. Keyed by defn name; parameters carry across boundaries,
    /// locals do not (reference-probed rule, SPEC §12.2).
    pub task_segments: HashMap<String, Vec<Vec<Statement>>>,
    /// 2026-08-31 (boundary ownership plan): per-export and per-frgn boundary
    /// ownership — Borrowed / Owned / ZeroCopy / Value / ZeroCost. Computed
    /// once in the frontend from protocol variant + direction (+ calling
    /// convention, defaulted to c_abi here since the glue config is not
    /// available in analyze_program; the GLUE wiring refines lto/wasm). See
    /// docs/plans/2026-08-31-boundary-ownership-inference.md.
    pub boundary_ownership: crate::analysis::boundary_ownership::BoundaryOwnershipResult,
    /// 2026-10-29 (destination ownership Phase R1): frontend semantic value
    /// facts, call summaries, escape sinks, and conservative destination
    /// classes. Analysis-only; backend lowering does not consume it yet. See
    /// docs/plans/2026-10-29-destination-ownership-reconciliation.md.
    pub destination_ownership: crate::analysis::destination_ownership::DestinationOwnershipPlan,
    /// 2026-11-16 (M2 tail-loop owned destruction): for each defn the tail-loop
    /// lowering runs on, the owned (String/List) parameter slots the loop must
    /// destroy, plus whether the base case hands the final value to the caller.
    /// Produced by the owned-storage pass (same detection that reports the
    /// `self-tail argN` census event), consumed by the LLVM backend: it extends
    /// `tail_loop_enabled` and emits the free-before-backedge / exit release.
    /// Empty means no loop-carried owned storage on any lowered defn.
    pub owned_tail_params: crate::hir::owned_storage::OwnedTailLoopPlan,
    /// 2026-11-20 (K3): per-callable provenance of owned returns (Static /
    /// Owned / Mixed). Consumed by the LLVM free dispatcher: a Free# on a
    /// possibly-static call result is a diagnostic, not an unsound @free
    /// (the detect_faces `free(): invalid pointer`).
    pub static_returns: crate::hir::owned_storage::StaticReturnSummary,
    /// 2026-09-13 (defn-liveness emission): the call-reachable defn/txn set.
    /// The backend emits ONLY these (plus keep_all when live code uses `::`
    /// reflection). Imports grant capability; liveness gates emission cost.
    /// See docs/architecture/defn-liveness.md.
    pub defn_liveness: crate::analysis::defn_liveness::DefnLiveness,
    /// 2026-10-12 (SPEC §8.6.1 Option B, plan 2026-10-11-coll-element-size.md):
    /// per-`Collection<dyn Trait>`-binding concrete sets + the dispatch form
    /// (§8.6.1 Inline/Switch/Vtable) each use-site is licensed to use.
    /// Computed once in the frontend (dyn_concrete_sets pass, mirroring the
    /// interpreter's reference resolution); the backend reads it at a
    /// collection-element read site to pick the dispatch form and to index
    /// the PER-COLLECTION tag table — never the global per-trait set.
    pub dyn_collection_info:
        std::collections::HashMap<String, crate::analysis::dyn_concrete_sets::DynCollectionInfo>,
    /// 2026-12-17 (issue #301): frontend proof for `parallel` foreach loops.
    /// The LLVM emitter consumes `facts_for` to decide whether the loop's
    /// state/global memory accesses may be covered by one LLVM access group
    /// and `llvm.loop.parallel_accesses`. Cloned bodies fall back to
    /// `inspect_loop` with the same environment.
    pub parallel_loops: crate::analysis::parallel_loop::ParallelLoopAnalysis,
    /// Typed post-desugar HIR, including the owned-storage release pass.
    pub hir: crate::hir::HirProgram,
    /// PE-1 revision-bound sidecar built once from the final HIR. LLVM
    /// consumers query it by `DefId`; no consumer rebuilds it per call site.
    pub hir_fact_layer: crate::hir::HirFactLayer,
    /// PE-5 C1: guard statements whose complete condition is proven false from
    /// the final HIR range facts. The emitter consumes these HIR statement IDs
    /// to omit the bounds-check branch while preserving the source guard.
    pub range_guard_elisions: crate::hir::RangeGuardElisionPlan,
    /// HIR tail-recursion and tail-loop plans, built once from the final HIR
    /// revision. HIR emission consumes these directly; AST fallback still
    /// builds plans from the reordered items.
    pub(crate) tail_plan: crate::analysis::tail_recursion::TailRecursionPlan,
    pub(crate) tail_loop: crate::analysis::tail_recursion::TailLoopPlan,
}

impl AnalysisResults {
    /// Compare against the actual emission order. This oracle also runs in
    /// release audits so a stale plan cannot silently authorize a backedge.
    fn verify_tail_plans(&self, items: &[TopLevel]) {
        use crate::analysis::tail_recursion as ast;
        let classes = ast::build_tail_recursion_plan(items);
        assert_eq!(
            self.tail_plan.defns, classes.defns,
            "HIR/AST tail-class drift"
        );
        let loops = ast::build_tail_loop_plan(items);
        for name in self.tail_loop.defns.symmetric_difference(&loops.defns) {
            eprintln!(
                "[tail-loop-dbg] {name}: ast predicates (sig,cleanup,arity_match,#calls) = {:?}",
                ast::debug_loop_predicates(items, name)
            );
        }
        assert_eq!(self.tail_loop.defns, loops.defns, "HIR/AST tail-loop drift");
    }
}

fn check_hir_parity() -> bool {
    cfg!(debug_assertions) || std::env::var_os("BRIEV_HIR_AUDIT").is_some()
}

/// 2026-12-22: build only the selected facts unless an audit needs
/// both. Keep the AST closure lazy, including any initializer copies.
fn select_analysis<T: PartialEq + std::fmt::Debug>(
    use_hir: bool,
    audit: bool,
    family: &str,
    hir: impl FnOnce() -> T,
    ast: impl FnOnce() -> T,
) -> T {
    if !use_hir {
        return ast();
    }
    let result = hir();
    if audit {
        assert_eq!(result, ast(), "HIR/AST {family} drift");
    }
    result
}

/// 2026-12-22: preserve diagnostic-only release runs while making an
/// explicit HIR audit enforce equality even without debug assertions.
fn check_reclamation(
    h: &crate::analysis::reclamation::ReclamationPlan,
    ast: &crate::analysis::reclamation::ReclamationPlan,
    audit: bool,
    drift_dir: Option<&std::path::Path>,
) {
    if h == ast {
        return;
    }
    if let Some(dir) = drift_dir.filter(|path| !path.as_os_str().is_empty()) {
        let _ = std::fs::write(dir.join("left.json"), format!("{h:#?}"));
        let _ = std::fs::write(dir.join("right.json"), format!("{ast:#?}"));
    }
    if audit {
        assert_eq!(h, ast, "HIR/AST reclamation-plan drift");
    }
}

/// Typed HIR emission is the default. The AST mode remains a parity control.
pub fn hir_emit_enabled() -> bool {
    // 2026-11-09 (H5 default flip, owner sign-off): typed-HIR emission is the
    // default. `BRIEV_HIR_EMIT=0|false|off|no` opts out for one release while
    // the remaining AST arms are deleted family-by-family; unset or any other
    // value keeps HIR on.
    match std::env::var("BRIEV_HIR_EMIT") {
        Ok(value) => !matches!(
            value.trim().to_ascii_lowercase().as_str(),
            "0" | "false" | "off" | "no"
        ),
        Err(_) => true,
    }
}

/// Intent: Run shared program analysis for backend code generation.
/// Returns an AnalysisResults with CallGraph, ParameterRanges, fusable pairs,
/// and dataflow errors. When optimize is true, runs extra analysis passes
/// and applies peephole optimization.
// 2026-07-14: Wire real transition graph and dependency graph analysis.
// RegionAnalyzer is stubbed until Phase 16 reimplements it.
// 2026-07-31: Frontend-driven dispatch — build per-txn loop shapes and
// swan-song hoists so the LLVM backend consumes structured analysis instead
// of re-deriving dispatch decisions from body re-walks.
// 2026-07-31: Phase 3 (§8.1) — `min_width` is the target-config vector-phi
// promotion gate (config/targets.dbvl `vector_min_width`), threaded into
// loop-shape building.
fn ast_task_segments(
    items: &[TopLevel],
    targets: &std::collections::HashSet<String>,
) -> HashMap<String, Vec<Vec<Statement>>> {
    items
        .iter()
        .filter_map(|item| {
            let TopLevel::Definition(d) = item else {
                return None;
            };
            if !targets.contains(&d.name) {
                return None;
            }
            let params: Vec<String> = d.parameters.iter().map(|(n, _)| n.clone()).collect();
            Some((
                d.name.clone(),
                crate::analysis::task_segments::split_task_body(&d.body, &params),
            ))
        })
        .collect()
}

/// `None` when any segment contains a node the HIR→AST boundary cannot
/// reconstruct (`Other`) — callers fall back to the AST result.
fn hir_task_segments(
    program: &crate::hir::HirProgram,
    targets: &std::collections::HashSet<String>,
) -> Option<HashMap<String, Vec<Vec<Statement>>>> {
    let mut out = HashMap::new();
    for c in program.callables.iter().filter(|c| {
        matches!(c.kind, crate::hir::HirCallableKind::Defn)
            && c.owner.is_none()
            && !c.trait_default
            && !c.exported
    }) {
        if !targets.contains(&c.name) {
            continue;
        }
        let params: Vec<String> = c.params.iter().map(|p| p.name.clone()).collect();
        let segments = crate::hir::task_segments::split_task_body(&c.body.statements, &params);
        let mut converted = Vec::with_capacity(segments.len());
        for seg in segments {
            converted.push(crate::hir::to_ast::stmt_body(&seg)?);
        }
        out.insert(c.name.clone(), converted);
    }
    Some(out)
}

/// Options shared by the checked-HIR and re-lowering analysis entry points.
/// 2026-11-08 (attr plan): `accel_mode` is the `--accel` compiler-mode
/// override (`None` = keyword-marked bodies, try mode).
pub struct AnalysisParams<'a> {
    pub optimize: bool,
    pub min_width: usize,
    pub type_universe: Option<&'a crate::type_universe::TypeUniverse>,
    pub accel_mode: Option<crate::analysis::accel::AccelMode>,
    pub fact_context: crate::hir::FactContext,
}

pub fn analyze_program(
    items: &[TopLevel],
    optimize: bool,
    min_width: usize,
    type_universe: Option<&crate::type_universe::TypeUniverse>,
    accel_mode: Option<crate::analysis::accel::AccelMode>,
) -> AnalysisResults {
    let hir = build_hir(items, type_universe);
    analyze_program_with_prepared_hir(
        items,
        hir,
        AnalysisParams {
            optimize,
            min_width,
            type_universe,
            accel_mode,
            fact_context: crate::hir::FactContext::default(),
        },
    )
}

/// Run backend analysis against a checked HIR built for this exact AST
/// revision. The pipeline uses this after its final AST mutation so the
/// backend does not lower a duplicate semantic program.
pub fn analyze_program_with_hir(
    items: &[TopLevel],
    hir: crate::hir::HirProgram,
    params: AnalysisParams<'_>,
) -> AnalysisResults {
    #[cfg(debug_assertions)]
    {
        let fresh = build_hir(items, params.type_universe);
        if hir != fresh {
            panic!(
                "prebuilt HIR does not match the current AST revision; rebuild it after every AST or universe mutation"
            );
        }
    }
    analyze_program_with_prepared_hir(items, hir, params)
}

// 2026-12-22: split the driver's shared-analysis time at pass boundaries.
// Keep one clock per invocation, including nested builds. Retire this report
// when the driver has a trace covering individual passes.
#[derive(Default)]
struct AnalysisTimings {
    last: Option<std::time::Instant>,
    intervals: Vec<(&'static str, u128)>,
}

impl AnalysisTimings {
    fn start() -> Self {
        let enabled =
            std::env::var_os("BRIEV_PHASE_TIMINGS").as_deref() == Some(std::ffi::OsStr::new("1"));
        Self {
            last: enabled.then(std::time::Instant::now),
            ..Self::default()
        }
    }

    fn finish(&mut self, pass: &'static str) {
        let Some(last) = &mut self.last else { return };
        let now = std::time::Instant::now();
        self.intervals.push((pass, (now - *last).as_micros()));
        *last = now;
    }

    fn report(self) {
        if self.intervals.is_empty() {
            return;
        }
        use std::fmt::Write;
        let mut line = String::from("analysis_timings");
        for (pass, us) in self.intervals {
            write!(line, " {pass}={us}us").expect("writing to a string");
        }
        eprintln!("{line}");
    }
}

fn analyze_program_with_prepared_hir(
    items: &[TopLevel],
    mut hir: crate::hir::HirProgram,
    params: AnalysisParams<'_>,
) -> AnalysisResults {
    let mut timings = AnalysisTimings::start();
    let AnalysisParams {
        optimize,
        min_width,
        type_universe,
        accel_mode,
        fact_context,
    } = params;
    let transition_graph =
        crate::analysis::transition_graph::ReactorTransitionGraph::build(items, &None, &vec![]);
    timings.finish("transitions");
    let empty_dependency_graph = || crate::analysis::dependency_graph::DependencyGraph {
        topo_order: Vec::new(),
        bit_index: std::collections::HashMap::new(),
        dependencies: std::collections::HashMap::new(),
        dependents: std::collections::HashMap::new(),
        is_trg: std::collections::HashSet::new(),
        all_vars: std::collections::HashSet::new(),
    };
    // 2026-11-10 (H5 port): variable dependency graph from typed HIR by
    // default; the AST result is the fallback and the debug oracle.
    let use_hir = hir_emit_enabled();
    let audit = check_hir_parity();
    // Compare the actual cycle before either error is projected to an
    // empty graph. A successful empty graph and a cycle are distinct.
    let dependency_graph = select_analysis(
        use_hir,
        audit,
        "dependency-graph",
        || crate::hir::dependency_graph::build(&hir).map_err(|e| e.cycle),
        || crate::analysis::dependency_graph::DependencyGraph::build(items).map_err(|e| e.cycle),
    )
    .unwrap_or_else(|_| empty_dependency_graph());
    timings.finish("dependencies");
    // 2026-11-05 (H4 slice A): loop shapes come from typed HIR under the
    // flag — LoopShape is AST-free, so this is a direct consumer flip with a
    // debug equality cross-check.
    let loop_shapes = select_analysis(
        use_hir,
        audit,
        "loop-shape",
        || {
            let hir_graph =
                crate::hir::transition_graph::HirReactorTransitionGraph::build(&hir, None, &[]);
            crate::hir::loop_shape::build_loop_shapes(&hir, &hir_graph, min_width)
        },
        || crate::analysis::loop_shape::build_loop_shapes(&transition_graph, items, min_width),
    );
    timings.finish("loops");
    let swan_songs = build_swan_songs(items, Some(&hir));
    timings.finish("swan_songs");
    // 2026-07-31: Phase 2 measurement passes (plan §7). Computed once here so
    // every backend consumer reads frontend analysis instead of re-walking
    // bodies. See docs/plans/2026-07-31-frontend-driven-dispatch.md §7.
    // 2026-11-05 (H5 inventory port 3): density from typed HIR under the
    // flag; debug builds and explicit audits assert exact AST equality.
    let density = select_analysis(
        use_hir,
        audit,
        "density",
        || crate::hir::density::compute_densities(&hir),
        || crate::analysis::density::compute_densities(items),
    );
    timings.finish("density");
    // 2026-11-05 (H5 inventory port 2): modulo partition from typed HIR under
    // the flag; debug builds and explicit audits assert exact AST equality.
    let modulo_partition = select_analysis(
        use_hir,
        audit,
        "modulo-partition",
        || crate::hir::modulo_partition::detect_modulo_partition(&hir),
        || crate::analysis::modulo_partition::detect_modulo_partition(items),
    );
    timings.finish("modulo");
    let inline_decisions = build_inline_decisions(items);
    let node_inline_decisions = if hir_emit_enabled() {
        let ast = build_node_inline_decisions(items);
        let h: HashMap<String, crate::analysis::inline_cost::InlineDecision> = hir
            .callables
            .iter()
            .filter(|c| {
                matches!(c.kind, crate::hir::HirCallableKind::Transaction)
                    && !c.exported
                    && c.sync_domains.is_empty()
            })
            .map(|c| {
                (
                    c.name.clone(),
                    crate::hir::inline_cost::node_inline_decision_hir(c),
                )
            })
            .collect();
        if h != ast {
            if let Ok(dir) = std::env::var("BRIEV_DRIFT_DIR") {
                let _ = std::fs::write(format!("{dir}/node_left.json"), format!("{h:#?}"));
                let _ = std::fs::write(format!("{dir}/node_right.json"), format!("{ast:#?}"));
            }
            debug_assert_eq!(h, ast, "HIR/AST node inline decision drift");
        }
        h
    } else {
        build_node_inline_decisions(items)
    };
    timings.finish("inlining");
    let has_unguarded_ffi = transition_graph.has_unguarded_ffi.clone();
    // 2026-07-31: Batch-loop decomposition derived from the swan-song-stripped
    // bodies (what the backend emits). The io boundary is the guard's
    // `count % N == 0` precondition interval.
    let batch_shapes = if hir_emit_enabled() {
        let ast = crate::analysis::batch_shape::detect_batch_shapes(&swan_songs);
        match hir_raw_swan_songs(&hir, items)
            .and_then(|raw| crate::hir::batch_shape::detect_batch_shapes(&raw))
        {
            Some(h) => {
                debug_assert_eq!(h, ast, "HIR/AST batch-shape drift");
                h
            }
            None => ast,
        }
    } else {
        crate::analysis::batch_shape::detect_batch_shapes(&swan_songs)
    };
    timings.finish("batches");
    // 2026-08-01 (D2): garbage scheduling — prove each heap-backed field's
    // reactor-ordered last consumer. Field initializers come from StateDecl +
    // top-level `let f: T = expr` (mirrors build_field_index); the node order
    // is the transition graph's deterministic firing order.
    let node_order: Vec<String> = transition_graph
        .nodes
        .iter()
        .map(|n| n.name.clone())
        .collect();
    // 2026-08-06 (fix): only foldable txns (with a bounded_pre) are scheduled
    // for frees — a non-bounded reactive last consumer has no sound free point.
    let foldable: std::collections::HashSet<String> = transition_graph
        .nodes
        .iter()
        .filter(|n| n.bounded_pre.is_some())
        .map(|n| n.name.clone())
        .collect();
    // 2026-11-05 (H5 inventory port 6): garbage scheduling from typed HIR
    // under the flag; debug builds assert exact AST equality. The field
    // initializer maps use the same rules: Int-0 default image for state decls,
    // the declared initializer for top-level lets (mirroring the AST
    // builder exactly). node_order/foldable stay transition-graph-derived
    // (already proven equal).
    let global_lifetime = select_analysis(
        use_hir,
        audit,
        "global-lifetime",
        || {
            let mut field_inits_hir: HashMap<String, crate::hir::expr::HirExpr> = HashMap::new();
            for g in &hir.globals {
                if g.is_state_decl {
                    field_inits_hir.entry(g.name.clone()).or_insert_with(|| {
                        crate::hir::expr::HirExpr {
                            id: crate::hir::ids::NodeId(0),
                            span: None,
                            ty: None,
                            kind: crate::hir::expr::HirExprKind::Literal(
                                crate::hir::expr::HirLiteral::Int(0),
                            ),
                        }
                    });
                } else if let Some(e) = &g.expr {
                    field_inits_hir
                        .entry(g.name.clone())
                        .or_insert_with(|| e.clone());
                }
            }
            crate::hir::global_lifetime::analyze(&hir, &field_inits_hir, &node_order, &foldable)
        },
        || {
            let mut field_inits: HashMap<String, crate::ast::Expr> = HashMap::new();
            for item in items {
                if let TopLevel::StateDecl(s) = item {
                    field_inits
                        .entry(s.name.clone())
                        .or_insert(crate::ast::Expr::Decimal(0));
                } else if let TopLevel::Statement(stmt) = item {
                    if let crate::ast::Statement::Let { name, expr, .. } = stmt.as_ref() {
                        if let Some(e) = expr {
                            field_inits.entry(name.clone()).or_insert_with(|| e.clone());
                        }
                    }
                }
            }
            crate::analysis::global_lifetime::analyze(items, &field_inits, &node_order, &foldable)
        },
    );
    timings.finish("lifetime");
    let observable_names = collect_observable_names(items);
    // 2026-11-05 (H4.1): first consumer flip. By default (BRIEV_HIR_EMIT=0 opts out) the coll
    // grow-guard / pre-grow proofs come from typed HIR; the AST proofs are
    // still computed in debug builds and must agree exactly (parity suites
    // pin this over the corpus). Emission is unchanged, so IR must stay
    // byte-identical — benchmarks/hir_emit_ab.sh is the gate.
    let coll_safe_txns = select_analysis(
        use_hir,
        audit,
        "coll safe-pair",
        || crate::hir::coll_length::analyze(&hir),
        || crate::analysis::coll_length::analyze(items),
    );
    let coll_pregrow = select_analysis(
        use_hir,
        audit,
        "coll pre-grow",
        || crate::hir::coll_length::analyze_pregrow(&hir),
        || crate::analysis::coll_length::analyze_pregrow(items),
    );
    // 2026-10-12 (SPEC §8.6.1 Option B): per-`Collection<dyn Trait>`-binding
    // concrete sets + the dispatch form each use-site may use. Computed once
    // in the frontend; the backend reads it at element read-sites (never
    // re-derives — the frontend-driven-dispatch pillar).
    // 2026-11-05 (H5 inventory port 4): dyn concrete sets from typed HIR
    // under the flag; debug builds assert exact AST equality.
    let dyn_collection_info = if hir_emit_enabled() {
        let ast = crate::analysis::dyn_concrete_sets::analyze(items);
        let hir = crate::hir::dyn_concrete_sets::analyze(&hir);
        debug_assert_eq!(hir, ast, "HIR/AST dyn-concrete-set drift");
        hir
    } else {
        crate::analysis::dyn_concrete_sets::analyze(items)
    };
    // 2026-11-05 (H4.1): spawn pools now return backend-neutral `PoolBound`
    // terms, so the HIR analysis is directly consumable. Debug builds assert
    // exact AST equality; emission rebuilds the bound expression from the
    // neutral shape (byte-identical IR).
    timings.finish("collections");
    let (spawn_pools, dependent_pools, _spawn_errors, spawn_storage) = if hir_emit_enabled() {
        let (ast_pools, ast_dep, ast_err, ast_storage) =
            crate::analysis::spawn_pool::analyze(items);
        let (hir_pools, hir_dep, hir_err, hir_storage) = crate::hir::spawn_pool::analyze(&hir);
        debug_assert_eq!(hir_pools, ast_pools, "HIR/AST spawn capacity drift");
        debug_assert_eq!(hir_dep, ast_dep, "HIR/AST dependent-term drift");
        debug_assert_eq!(hir_err, ast_err, "HIR/AST spawn-error drift");
        debug_assert_eq!(hir_storage, ast_storage, "HIR/AST spawn-storage drift");
        (hir_pools, hir_dep, hir_err, hir_storage)
    } else {
        crate::analysis::spawn_pool::analyze(items)
    };
    // 2026-08-26 (async Phase C): segment every SPAWN-TARGETED defn once.
    // Non-targeted defns keep their ordinary single-body lowering.
    // 2026-11-05 (H4.1): spawn targets and task segment boundaries come from
    // HIR under the flag. Segment bodies are reconstructed to AST at this
    // boundary (the emitter still walks AST); any unsupported HIR node makes
    // the whole program fall back to the AST result — never a guessed body.
    let spawn_targets = if hir_emit_enabled() {
        let ast = crate::analysis::task_segments::collect_spawn_targets(items);
        let h = crate::hir::task_segments::collect_spawn_targets(&hir);
        debug_assert_eq!(h, ast, "HIR/AST spawn-target drift");
        h
    } else {
        crate::analysis::task_segments::collect_spawn_targets(items)
    };
    let task_segments: HashMap<String, Vec<Vec<Statement>>> = if hir_emit_enabled() {
        let ast = ast_task_segments(items, &spawn_targets);
        let converted = hir_task_segments(&hir, &spawn_targets);
        match converted {
            Some(segs) => {
                debug_assert_eq!(segs, ast, "HIR/AST task-segment drift");
                segs
            }
            None => ast,
        }
    } else {
        ast_task_segments(items, &spawn_targets)
    };
    timings.finish("workers");
    let module_metadata = collect_module_metadata(items);
    let accel = if hir_emit_enabled() {
        let ast = crate::analysis::accel::analyze(items, type_universe, accel_mode);
        let h = crate::hir::accel::analyze(&hir, type_universe, accel_mode);
        debug_assert_eq!(
            crate::analysis::accel::canonical_entries(&h),
            crate::analysis::accel::canonical_entries(&ast),
            "HIR/AST accel-entry drift"
        );
        h
    } else {
        crate::analysis::accel::analyze(items, type_universe, accel_mode)
    };
    // 2026-09-18 (M3.5, plan coalesced-kv-memory-path): the coalescing
    // analysis — under the analysis-transparency doctrine the compiler
    // must show what the fastest code would be. Advisory only: layout is
    // part of the program's host contract (field tables, seed, append
    // ranges), so the compiler reports the proven stride and the
    // mechanical fix; the author decides.
    if !accel.is_empty() {
        let consts = crate::backend::ptx::module_expr_consts(items);
        let coalescing = if hir_emit_enabled() {
            let ast = crate::analysis::coalescing::analyze_coalescing(items, &accel, &consts);
            let h = crate::hir::coalescing::analyze(&hir, &accel);
            debug_assert_eq!(h, ast, "HIR/AST coalescing diagnostic drift");
            h
        } else {
            crate::analysis::coalescing::analyze_coalescing(items, &accel, &consts)
        };
        for d in coalescing {
            eprintln!("warning: [{}] {}", d.code, d.title);
            for e in &d.explanation {
                eprintln!("  {e}");
            }
            for h in &d.hints {
                eprintln!("  Hint: {h}");
            }
        }
    }
    // 2026-09-14 (gpu_schedule Phase 1): the node read/write-set DAG —
    // producer-before-consumer topo order + independence proofs, consumed
    // by the GPU runner's dispatch (frontend-driven; see the plan doc).
    // Phase 3: array layout metadata feeds the slot-reuse greedy (same
    // total bytes) AND the epilogue-fusion gate (element width — the runner
    // fuses f32 producers only). Computed via the shared layout rule.
    let array_meta: std::collections::HashMap<String, crate::analysis::gpu_schedule::ArrayMeta> = {
        let mut sb = crate::backend::spirv::SpirvBuilder::new().with_universe(
            type_universe.unwrap_or(&crate::type_universe::TypeUniverse::new()),
            64,
        );
        crate::backend::spirv::lower::collect_state_fields(items)
            .iter()
            .filter_map(|f| {
                let bytes =
                    crate::backend::spirv::lower::FnLowerer::field_storage_bytes(&mut sb, &f.ty)
                        .ok()? as u64;
                // Element width: the array's inner scalar, else the type.
                let inner = match &f.ty {
                    crate::ast::Type::Vector(inner, _) => (**inner).clone(),
                    other => other.clone(),
                };
                let elem = sb.scalar_storage_bytes(&inner).ok()? as u64;
                Some((
                    f.name.clone(),
                    crate::analysis::gpu_schedule::ArrayMeta { bytes, elem },
                ))
            })
            .collect()
    };
    let gpu_schedule = if hir_emit_enabled() {
        let f16_acc = crate::config_tuning::ir_lowering().ptx_tensor_f16acc;
        let ast =
            crate::analysis::gpu_schedule::build_schedule(items, &accel, &array_meta, f16_acc);
        let h = crate::hir::gpu_schedule::build_schedule(&hir, &accel, &array_meta, f16_acc);
        debug_assert_eq!(h, ast, "HIR/AST GPU schedule drift");
        h
    } else {
        crate::analysis::gpu_schedule::build_schedule(
            items,
            &accel,
            &array_meta,
            crate::config_tuning::ir_lowering().ptx_tensor_f16acc,
        )
    };
    // 2026-09-02 (plan 2026-09-02-image-and-dehashtag, revised): image
    // storage strategy — the frontend's storage decision for texel-formatted
    // write buffers. Opt-in until measured (the coopmat precedent; promote
    // on ledger evidence).
    let image_storage = if hir_emit_enabled() {
        let enabled = crate::config_tuning::ir_lowering().spirv_image_storage;
        let ast = crate::analysis::image_storage::detect(items, &accel, type_universe, enabled);
        let h = crate::hir::image_storage::detect(&hir, &accel, type_universe, enabled);
        debug_assert_eq!(h, ast, "HIR/AST image-storage drift");
        h
    } else {
        crate::analysis::image_storage::detect(
            items,
            &accel,
            type_universe,
            crate::config_tuning::ir_lowering().spirv_image_storage,
        )
    };
    timings.finish("accelerator");
    // 2026-08-31 (boundary ownership plan): classify every export/frgn
    // parameter and return. The calling convention is defaulted to c_abi here
    // (the glue config lives in compile.rs); the GLUE wiring refines
    // lto/wasm_import when it consumes the result.
    // 2026-11-05 (H4.1): second and third consumer flips. HIR and AST produce
    // the same consumer-facing types for boundary ownership and defn
    // liveness. HIR is the default, with BRIEV_HIR_EMIT=0 as the AST
    // control. The reclamation plan shares the selected liveness set.
    // 2026-12-22: compare both fields even when reflection keeps all
    // definitions. Keep the pair until both producers share a verdict type.
    let (live, keep_all) = select_analysis(
        use_hir,
        audit,
        "defn-liveness",
        || {
            let h = crate::hir::defn_liveness::DefnLiveness::build(&hir);
            (h.live, h.keep_all)
        },
        || {
            let ast = crate::analysis::defn_liveness::DefnLiveness::build(items);
            (ast.live, ast.keep_all)
        },
    );
    let defn_liveness = crate::analysis::defn_liveness::DefnLiveness { live, keep_all };
    timings.finish("liveness");
    let boundary_ownership = select_analysis(
        use_hir,
        audit,
        "boundary-ownership",
        || {
            crate::hir::boundary_ownership::compute_boundary_ownership(&hir, type_universe, &|_| {
                None
            })
        },
        || {
            crate::analysis::boundary_ownership::compute_boundary_ownership(
                items,
                type_universe,
                &|_| None,
            )
        },
    );
    timings.finish("boundary");
    let ast_analysis =
        crate::analysis::reclamation::AstAnalysis::new(items, &defn_liveness.live, type_universe);
    let registered =
        use_hir.then(|| crate::hir::reclamation::Registered::new(&hir, items, type_universe));
    let (reclamation, tuple_placements, region_frames) = if let Some(index) = &registered {
        let drift_dir = std::env::var_os("BRIEV_DRIFT_DIR");
        let check_ast =
            audit || drift_dir.is_some() || std::env::var_os("BRIEV_DIAG_RECLAMATION").is_some();
        let ast = check_ast.then(|| ast_analysis.reclamation());
        let (h, placements, frames) = index.solve_with_plans();
        if let Some(ast) = ast {
            check_reclamation(
                &h,
                &ast,
                audit,
                drift_dir.as_deref().map(std::path::Path::new),
            );
        }
        (h, placements, frames)
    } else {
        (
            ast_analysis.reclamation(),
            crate::hir::reclamation::TuplePlacementPlan::default(),
            crate::hir::reclamation::RegionFrameFacts::default(),
        )
    };
    timings.finish("reclamation");
    let overwrite_loops = match registered {
        Some(index) => select_analysis(
            true,
            audit,
            "overwrite plan",
            || index.overwrite_loops(&reclamation),
            || ast_analysis.overwrite_loops(&reclamation),
        ),
        None => ast_analysis.overwrite_loops(&reclamation),
    };
    timings.finish("overwrite");
    // 2026-11-14 (A/B byte-identity, recommender): owned-storage releases are
    // statements (`ReleaseOwned`/`TempTransfer`) that the HIR statement walk
    // emits natively in BOTH modes; gating the insertion on HIR mode made the
    // AST-expression path skip every release, so the two emissions diverged
    // (HIR freed a consumed substring, AST leaked it). The insertion is an
    // analysis result, not an emission choice: run it unconditionally.
    let (owned_tail_params, static_returns) = {
        let escapes = crate::analysis::allocation::summarize_escapes(items);
        timings.finish("escapes");
        crate::hir::owned_storage::insert_releases(&mut hir, &escapes)
    };
    timings.finish("releases");
    let hir_fact_layer =
        crate::hir::build_fact_layer_with_universe(&hir, fact_context, type_universe);
    timings.finish("facts");
    // Lifetime decisions use the bindings and direct call targets of this
    // exact post-release-insertion HIR revision.
    let allocation_lifetimes = crate::hir::allocation_lifetime::analyze(&hir, &hir_fact_layer);
    timings.finish("allocation-lifetime");
    let range_guard_elisions = crate::hir::build_range_guard_elision_plan(&hir, &hir_fact_layer);
    timings.finish("range-guards");
    let loop_descriptors =
        crate::hir::build_loop_descriptors_from_layer(&hir, &loop_shapes, &hir_fact_layer);
    timings.finish("loop-descriptors");
    let mut destination_ownership = crate::analysis::destination_ownership::analyze(items);
    // D6: LoopShape.local_fields is the canonical Local proof and joins the
    // destination plan directly; no body is re-walked and no duplicate map is
    // carried through AnalysisResults.
    crate::analysis::destination_model::attach_loop_engine_plans(
        &mut destination_ownership.generalized,
        &loop_shapes,
    );
    timings.finish("destinations");
    // 2026-12-17 (issue #301): compute once in the frontend; the LLVM emitter
    // only consumes the result (or the same proof for a cloned body).
    let parallel_loops = crate::analysis::parallel_loop::analyze(items);
    timings.finish("parallel");
    let (tail_plan, tail_loop) = crate::hir::tail_recursion::build_tail_plans(&hir);
    timings.finish("tail");
    let result = AnalysisResults {
        overwrite_loops,
        reclamation,
        allocation_lifetimes,
        tuple_placements,
        region_frames,
        static_returns,
        tail_plan,
        tail_loop,
        call_graph: CallGraph::new(),
        param_ranges: ParameterRanges::new(),
        fusable_pairs: Vec::new(),
        dataflow_errors: Vec::new(),
        optimize_mode: optimize,
        transition_graph,
        loop_descriptors,
        // 2026-11-15 (thread-assignment plan): the `on thread <N>` plan. The
        // refusal gate lives in compile.rs (which owns the interprocedural
        // effect summary); here only the assignment map is needed, so the
        // resource map is empty and any errors it would raise are the gate's
        // job, not this call's. compile.rs overwrites this field with the
        // gate-validated plan.
        thread_plan: crate::analysis::thread_plan::run_thread_gate(
            items,
            &crate::analysis::resource_effects::ResourceMap::default(),
        )
        .plan,
        // 2026-11-05 (H5 inventory port 1): web commit writes from typed
        // HIR under the flag; debug builds assert exact AST equality.
        web_commit_writes: if hir_emit_enabled() {
            let ast = crate::analysis::web_commits::analyze(items);
            let hir = crate::hir::web_commits::analyze(&hir);
            debug_assert_eq!(hir, ast, "HIR/AST web-commit drift");
            hir
        } else {
            crate::analysis::web_commits::analyze(items)
        },
        region_analyzer: {
            // 2026-11-11 (H5): the HIR analyzer is the only implementation
            // (the AST one is the debug oracle while the opt-out window is
            // open). Emission’s opt-out remains separate.
            let h = RegionAnalyzer::analyze(&hir);
            if hir_emit_enabled() {
                let ast = crate::analysis::region::RegionAnalyzer::analyze(items);
                debug_assert_eq!(
                    h.consumer_fingerprint(),
                    ast.consumer_fingerprint(),
                    "HIR/AST region-analyzer drift"
                );
            }
            h
        },
        dependency_graph,
        loop_shapes,
        swan_songs,
        density,
        modulo_partition,
        has_unguarded_ffi,
        inline_decisions,
        node_inline_decisions,
        batch_shapes,
        global_lifetime,
        observable_names,
        coll_safe_txns,
        coll_pregrow,
        module_metadata,
        accel,
        gpu_schedule,
        image_storage,
        spawn_pools,
        dependent_pools,
        spawn_storage,
        task_segments,
        boundary_ownership,
        destination_ownership,
        owned_tail_params,
        electronics: {
            // 2026-11-12 (H5): HIR netlist is the default; the AST result is
            // the debug oracle while BRIEV_HIR_EMIT is on.
            let h = crate::hir::electronics::derive_netlist(&hir);
            if hir_emit_enabled() {
                let ast = crate::analysis::electronics::derive_netlist(items);
                debug_assert_eq!(h, ast, "HIR/AST electronics drift");
            }
            h
        },
        defn_liveness,
        dyn_collection_info,
        parallel_loops,
        hir,
        hir_fact_layer,
        range_guard_elisions,
    };
    timings.finish("finalize");
    timings.report();
    result
}

/// 2026-11-05 (H4.1): lower the post-desugar AST to typed HIR exactly once per
/// analysis run. The default path additionally verifies the id/export
/// invariants so a future HIR-driven family cannot consume a malformed tree;
/// the flag never changes emitted IR yet.
fn build_hir(
    items: &[TopLevel],
    type_universe: Option<&crate::type_universe::TypeUniverse>,
) -> crate::hir::HirProgram {
    let mut program = crate::hir::lower_program(items);
    let graph = crate::casting::graph::CastingGraph::new();
    // 2026-11-09 (A1, cast-via scoping): best-effort HIR expression typing +
    // explicit cast-path resolution. Advisory: codegen still derives register
    // types at emission; an untyped node stays `None`.
    if let Some(universe) = type_universe {
        crate::hir::typing::annotate_types(&mut program, universe, &graph);
    }
    // 2026-11-09 (verification program P1): verify always in debug builds,
    // and in release when the HIR-emit flag asks for the extra check. A
    // violation is a compiler bug, never a program error.
    if cfg!(debug_assertions) || hir_emit_enabled() {
        verify_or_report(&program, type_universe, &graph);
    }
    program
}

fn verify_or_report(
    program: &crate::hir::HirProgram,
    type_universe: Option<&crate::type_universe::TypeUniverse>,
    graph: &crate::casting::graph::CastingGraph,
) {
    let mut failures: Vec<String> = Vec::new();
    if let Err(err) = crate::hir::verify(program) {
        failures.push(err);
    }
    if let Some(universe) = type_universe {
        if let Err(err) = crate::hir::verify_typed(program, universe, graph) {
            failures.push(err);
        }
    }
    if failures.is_empty() {
        return;
    }
    let message = format!("HIR verification failed: {}", failures.join("; "));
    if cfg!(debug_assertions) {
        panic!("{message}");
    }
    eprintln!("{message}");
}

/// 2026-08-06 (accel plan): merge `TopLevel::ModuleMetadata` nodes into one
/// module map (SPEC §8.9). Last binding wins per key, matching the parser's
/// merge semantics across consecutive top-level `attr` lines.
fn collect_module_metadata(items: &[TopLevel]) -> HashMap<String, crate::ast::PropertyValue> {
    let mut out = HashMap::new();
    for item in items {
        if let TopLevel::ModuleMetadata(map) = item {
            out.extend(map.iter().map(|(k, v)| (k.clone(), v.clone())));
        }
    }
    out
}

/// 2026-08-04 (out-observability plan): collect the liveness-root names —
/// `out defn`/`out node`/`out txn` names, plus `out`/`vol`-marked `let`
/// variables (vol implies out). Direct-only: a pure function that calls an
/// `out` function is not itself pinned (the out function's own body is a root,
/// so anything it calls survives inside it).
fn collect_observable_names(items: &[TopLevel]) -> std::collections::HashSet<String> {
    use crate::ast::Annotation;
    let mut names = std::collections::HashSet::new();
    let has_out = |modifiers: &[Annotation]| modifiers.iter().any(|m| m.name == "out");
    for item in items {
        match item {
            TopLevel::Definition(d) if has_out(&d.modifiers) => {
                names.insert(d.name.clone());
            }
            TopLevel::Transaction(t) if has_out(&t.modifiers) => {
                names.insert(t.name.clone());
            }
            // StateDecl has no modifiers; `out`/`vol` state fields are captured
            // via their top-level `let` sites below.
            TopLevel::Statement(stmt) => {
                collect_let_observable_names(stmt, &mut names);
            }
            _ => {}
        }
    }
    names
}

/// Recursively find `let` statements marked `out` or `vol` and add their
/// variable names to the observable set. Walks blocks and guards.
fn collect_let_observable_names(stmt: &Statement, names: &mut std::collections::HashSet<String>) {
    match stmt {
        Statement::Let {
            name, modifiers, ..
        } if modifiers.iter().any(|m| m.name == "out" || m.name == "vol") => {
            names.insert(name.clone());
        }
        Statement::Block(body) => {
            for s in body {
                collect_let_observable_names(s, names);
            }
        }
        Statement::Guarded(_, body) => {
            for s in body {
                collect_let_observable_names(s, names);
            }
        }
        _ => {}
    }
}

/// Compute the callable-txn auto-inline decision for every transaction.
///
/// 2026-07-31: Phase 2 (§7.3) — keyed by txn name. The LLVM backend reads
/// `inline_decisions[name]` in emit_callable_txn instead of re-deriving the
/// `params < 8 && body < 20` heuristic. Only callable txns (non-reactive)
/// consult the map, but computing for all transactions is harmless.
fn build_inline_decisions(
    items: &[TopLevel],
) -> HashMap<String, crate::analysis::inline_cost::InlineDecision> {
    let mut out = HashMap::new();
    for item in items {
        if let TopLevel::Transaction(t) = item {
            out.insert(
                t.name.clone(),
                crate::analysis::inline_cost::callable_inline_decision(t),
            );
        }
    }
    out
}

/// Compute the reactive node-txn auto-inline decision for every transaction.
///
/// 2026-10-16 (cpp-vs-briev P2, flaw 2): the reactive emitters' alwaysinline
/// fallback consumes this instead of always inlining acyclic node bodies.
/// Weighted cost only — see `node_inline_decision` for why FFI-calling node
/// bodies stay eligible.
fn build_node_inline_decisions(
    items: &[TopLevel],
) -> HashMap<String, crate::analysis::inline_cost::InlineDecision> {
    let mut out = HashMap::new();
    for item in items {
        if let TopLevel::Transaction(t) = item {
            out.insert(
                t.name.clone(),
                crate::analysis::inline_cost::node_inline_decision(t),
            );
        }
    }
    out
}

/// Hoist the swan song from every transaction body, keyed by txn name.
///
/// 2026-07-31: The state-field set must match the backend's `field_index_map`
/// keys, which includes BOTH `TopLevel::StateDecl` AND top-level
/// `TopLevel::Statement(Let)` (build_field_index mod.rs:3634/3715). The hoist's
/// let-to-field remap gates on this set — a `let nesc` binding assigned from a
/// state field is only rewritten to that field when the set contains it. Using
/// `loop_shape::collect_state_fields` (the same collector the LoopShape bound
/// resolution uses) keeps the remap, the shape, and the backend field index in
/// agreement. See docs/plans/2026-07-31-frontend-driven-dispatch.md §6.
fn build_swan_songs(
    items: &[TopLevel],
    hir: Option<&crate::hir::HirProgram>,
) -> HashMap<String, (Vec<Statement>, Vec<Vec<Statement>>)> {
    let state_fields = crate::analysis::loop_shape::collect_state_fields(items);
    // 2026-11-05 (H4 slice B): under the flag the hoist runs on typed HIR and
    // crosses the lossless HIR→AST boundary; any unsupported node falls back
    // to the AST result for the whole program (never a guessed body). Debug
    // builds assert exact AST equality. The txn set mirrors the AST loop:
    // BARE top-level transactions only (sync/export-wrapped copies are not
    // raw `TopLevel::Transaction` items).
    if let Some(hir) = hir {
        if hir_emit_enabled() {
            if let Some(hir_songs) = hir_swan_songs(hir, &state_fields) {
                let ast_songs = ast_swan_songs(items, &state_fields);
                debug_assert_eq!(hir_songs, ast_songs, "HIR/AST swan-song drift");
                return hir_songs;
            }
        }
    }
    ast_swan_songs(items, &state_fields)
}

fn ast_swan_songs(
    items: &[TopLevel],
    state_fields: &std::collections::HashSet<String>,
) -> HashMap<String, (Vec<Statement>, Vec<Vec<Statement>>)> {
    let mut songs = HashMap::new();
    for item in items {
        if let TopLevel::Transaction(t) = item {
            let (stripped, hoisted) =
                crate::analysis::swan_song::hoist_swan_song(&t.body, state_fields);
            songs.insert(t.name.clone(), (stripped, hoisted));
        }
    }
    songs
}

/// `None` when any hoisted body contains a node the boundary cannot
/// reconstruct (`Other`).
/// Raw (HIR) swan-song bodies for analyses that consume HIR statements
/// directly (batch-shape detection). Same txn filter as the AST build.
fn hir_raw_swan_songs(
    program: &crate::hir::HirProgram,
    items: &[TopLevel],
) -> Option<
    HashMap<
        String,
        (
            Vec<crate::hir::stmt::HirStmt>,
            Vec<Vec<crate::hir::stmt::HirStmt>>,
        ),
    >,
> {
    let state_fields = crate::analysis::loop_shape::collect_state_fields(items);
    let mut songs = HashMap::new();
    for c in program.callables.iter().filter(|c| {
        matches!(c.kind, crate::hir::HirCallableKind::Transaction)
            && c.owner.is_none()
            && !c.exported
            && c.sync_domains.is_empty()
    }) {
        songs.insert(
            c.name.clone(),
            crate::hir::swan_song::hoist_swan_song(&c.body.statements, &state_fields),
        );
    }
    Some(songs)
}

fn hir_swan_songs(
    program: &crate::hir::HirProgram,
    state_fields: &std::collections::HashSet<String>,
) -> Option<HashMap<String, (Vec<Statement>, Vec<Vec<Statement>>)>> {
    let mut songs = HashMap::new();
    for c in program.callables.iter().filter(|c| {
        matches!(c.kind, crate::hir::HirCallableKind::Transaction)
            && c.owner.is_none()
            && !c.exported
            && c.sync_domains.is_empty()
    }) {
        let (stripped, hoisted) =
            crate::hir::swan_song::hoist_swan_song(&c.body.statements, state_fields);
        let stripped = crate::hir::to_ast::stmt_body(&stripped)?;
        let mut hoisted_ast = Vec::with_capacity(hoisted.len());
        for body in &hoisted {
            hoisted_ast.push(crate::hir::to_ast::stmt_body(body)?);
        }
        songs.insert(c.name.clone(), (stripped, hoisted_ast));
    }
    Some(songs)
}

/// Intent: Apply peephole optimization after analysis. Returns a new set of top-level items
/// with redundant assignments, dead expressions, and foldable constants removed.
/// Only called when optimize mode is active.
pub fn run_peephole(items: &[TopLevel], analysis: &AnalysisResults) -> Vec<TopLevel> {
    if !analysis.optimize_mode {
        return items.to_vec();
    }
    items.to_vec()
}

/// Intent: Return the list of hashtags supported by a given backend name.
pub fn supported_hashtags(backend: &str) -> Vec<&'static str> {
    match backend {
        "llvm" => {
            vec![
                "volatile",
                "sfence",
                "lfence",
                "mfence",
                "aligned",
                "packed",
                "inline",
                "unroll",
                "vectorize",
                "gpu",
            ]
        }
        "webstack" => {
            vec!["volatile", "aligned"]
        }
        "circt" => {
            vec!["clock", "register", "gate", "posedge", "negedge"]
        }
        _ => {
            vec![] // unknown backend — no known support
        }
    }
}

/// Intent: Result of validating a single hashtag against a backend.
#[derive(Debug, Clone, PartialEq)]
pub enum HashtagValidation {
    Supported,
    UnsupportedAdvisory(String),
    UnsupportedMandatory(String),
}

/// Intent: Validate a list of hashtags against a given backend.
/// Returns a list of validation results — callers should emit
/// warnings for `UnsupportedAdvisory` and errors for `UnsupportedMandatory`.
pub fn validate_hashtags(hashtags: &[Annotation], backend: &str) -> Vec<HashtagValidation> {
    let supported = supported_hashtags(backend);
    let mut results = Vec::new();

    for tag in hashtags {
        if is_scoped_elsewhere(tag, backend) {
            continue;
        }
        results.push(validate_single_hashtag(tag, &supported));
    }

    results
}

fn is_scoped_elsewhere(tag: &Annotation, backend: &str) -> bool {
    return false;
}

fn validate_single_hashtag(tag: &Annotation, supported: &[&'static str]) -> HashtagValidation {
    if supported.contains(&tag.name.as_str()) {
        HashtagValidation::Supported
    } else {
        HashtagValidation::UnsupportedAdvisory(tag.name.clone())
    }
}

/// Intent: Collect all hashtags from a list of statements recursively.
fn collect_hashtags_from_body(body: &[Statement]) -> Vec<crate::ast::Annotation> {
    let mut tags = Vec::new();
    for stmt in body {
        match stmt {
            Statement::Let { modifiers, .. } => tags.extend(modifiers.clone()),
            Statement::Guarded(_, stmts) => tags.extend(collect_hashtags_from_body(stmts)),
            _ => {}
        }
    }
    tags
}

/// Intent: Validate all hashtags in a program against the target backend.
/// Returns true if there are NO unsupported mandatory tag errors.
/// Prints warnings/eprintfs for unsupported tags.
pub fn validate_hashtags_in_program(items: &[TopLevel], backend: &str, strict: bool) -> bool {
    let mut all_tags: Vec<crate::ast::Annotation> = Vec::new();

    for item in items {
        match item {
            TopLevel::Transaction(txn) => {
                all_tags.extend(txn.modifiers.clone());
                all_tags.extend(collect_hashtags_from_body(&txn.body));
            }
            TopLevel::Definition(defn) => {
                all_tags.extend(defn.modifiers.clone());
                all_tags.extend(collect_hashtags_from_body(&defn.body));
            }
            _ => {}
        }
    }

    let results = validate_hashtags(&all_tags, backend);
    let mut has_errors = false;

    for result in &results {
        match result {
            HashtagValidation::Supported => {}
            HashtagValidation::UnsupportedAdvisory(name) => {
                eprintln!(
                    "warning: Hashtag #{} is not supported by {} backend (advisory, ignored)",
                    name, backend
                );
            }
            HashtagValidation::UnsupportedMandatory(name) => {
                eprintln!(
                    "error: Mandatory hashtag #!{} is not supported by {} backend",
                    name, backend
                );
                if strict {
                    eprintln!(
                        "  Hint: Use a different backend, remove the tag, or add fallbacks with #!A|B|C"
                    );
                }
                has_errors = true;
            }
        }
    }

    !has_errors
}

/// Intent: Collect all identifiers referenced by an expression.
pub fn collect_expr_identifiers(expr: &Expr, ids: &mut std::collections::HashSet<String>) {
    match expr {
        Expr::Char(_) => {}
        // 2026-09-28 (E3): the `[*]` selector is a leaf — no identifiers inside.
        Expr::Wildcard => {}
        Expr::BeginProgram => {}
        Expr::Consume(inner) => {
            collect_expr_identifiers(inner, ids);
        }
        Expr::Await(inner) => {
            collect_expr_identifiers(inner, ids);
        }
        Expr::Identifier(n) => {
            ids.insert(n.clone());
        }
        Expr::BinaryOp(_, l, r) => {
            collect_expr_identifiers(l, ids);
            collect_expr_identifiers(r, ids);
        }
        Expr::UnaryOp(_, e) | Expr::Cast(e, _) | Expr::IsType(e, _) | Expr::Field(e, _) => {
            collect_expr_identifiers(e, ids);
        }
        Expr::Call(_, args, _) | Expr::Spawn { args, .. } => {
            for arg in args {
                collect_expr_identifiers(arg, ids);
            }
        }
        Expr::Index(list, idx) => {
            collect_expr_identifiers(list, ids);
            collect_expr_identifiers(idx, ids);
        }
        Expr::List(elems) | Expr::Tuple(elems) => {
            for elem in elems {
                collect_expr_identifiers(elem, ids);
            }
        }
        Expr::If(cond, then, else_) => {
            collect_expr_identifiers(cond, ids);
            collect_expr_identifiers(then, ids);
            if let Some(else_expr) = else_ {
                collect_expr_identifiers(else_expr, ids);
            }
        }
        Expr::Match(expr, arms) => {
            collect_expr_identifiers(expr, ids);
            for arm in arms {
                if let Some(guard) = &arm.guard {
                    collect_expr_identifiers(guard, ids);
                }
                collect_expr_identifiers(&arm.body, ids);
            }
        }
        Expr::Block(stmts) => {
            ids.extend(collect_read_identifiers(stmts));
        }
        Expr::Lambda(_, body) => {
            collect_expr_identifiers(body, ids);
        }
        Expr::Within(outer, inner) => {
            collect_expr_identifiers(outer, ids);
            collect_expr_identifiers(inner, ids);
        }
        Expr::DerivationBlock(db) => {
            for ex in &db.examples {
                for input in &ex.inputs {
                    collect_expr_identifiers(input, ids);
                }
                collect_expr_identifiers(&ex.output, ids);
            }
        }
        Expr::Deref(inner) => {
            collect_expr_identifiers(inner, ids);
        }
        Expr::AddrOf(inner) => {
            collect_expr_identifiers(inner, ids);
        }
        Expr::Consume(inner) => {
            collect_expr_identifiers(inner, ids);
        }
        Expr::Field(recv, _) | Expr::Reflect(recv, _, _) => {
            collect_expr_identifiers(recv, ids);
        }
        Expr::MethodCall(recv, _, args, _) => {
            collect_expr_identifiers(recv, ids);
            for a in args {
                collect_expr_identifiers(a, ids);
            }
        }
        Expr::FormattingAnnotation(_) | Expr::StructLiteral { .. } => {}
        Expr::Decimal(_)
        | Expr::TaggedLiteral(_, _)
        | Expr::Bool(_)
        | Expr::Float(_)
        | Expr::Quoted(_)
        | Expr::TaggedQuotedLiteral(_, _) => {}
        Expr::PluginIntercept { args, .. } => {
            for a in args {
                collect_expr_identifiers(a, ids);
            }
        }
        Expr::Exists(name) => {
            panic!("compile-time existence check '{}' reached codegen", name)
        }
        Expr::UnitLiteral { .. } => {}
        Expr::Slice {
            array,
            start,
            end,
            stride,
        } => {
            collect_expr_identifiers(array, ids);
            if let Some(e) = start.as_deref() {
                collect_expr_identifiers(e, ids);
            }
            if let Some(e) = end.as_deref() {
                collect_expr_identifiers(e, ids);
            }
            if let Some(e) = stride.as_deref() {
                collect_expr_identifiers(e, ids);
            }
        }
        Expr::Range {
            start,
            end,
            inclusive: _,
        } => {
            collect_expr_identifiers(start, ids);
            collect_expr_identifiers(end, ids);
        }
    }
}

pub use crate::ast_helpers::{collect_assigned_identifiers, collect_read_identifiers};

/// Intent: Detect pairs of transactions where post(A) implies pre(B),
/// meaning they could be fused into a single atomic transaction.
pub fn detect_fusable_pairs(items: &[TopLevel]) -> Vec<(String, String)> {
    let txns: Vec<&crate::ast::Transaction> = items
        .iter()
        .filter_map(|item| {
            if let TopLevel::Transaction(txn) = item {
                Some(txn)
            } else {
                None
            }
        })
        .collect();

    let mut all_writes: Vec<Vec<String>> = Vec::new();
    let mut all_reads: Vec<std::collections::HashSet<String>> = Vec::new();
    let mut all_post_ids: Vec<std::collections::HashSet<String>> = Vec::new();
    let mut all_pre_ids: Vec<std::collections::HashSet<String>> = Vec::new();

    for txn in &txns {
        all_writes.push(collect_assigned_identifiers(&txn.body));
        all_reads.push(collect_read_identifiers(&txn.body));
        let mut post_ids = std::collections::HashSet::new();
        collect_expr_identifiers(&txn.contract.post_condition, &mut post_ids);
        all_post_ids.push(post_ids);
        let mut pre_ids = std::collections::HashSet::new();
        collect_expr_identifiers(&txn.contract.pre_condition, &mut pre_ids);
        all_pre_ids.push(pre_ids);
    }

    let mut pairs = Vec::new();
    for i in 0..txns.len() {
        for j in 0..txns.len() {
            if i == j {
                continue;
            }
            let fusable = all_writes[i].iter().any(|w| all_pre_ids[j].contains(w))
                || all_post_ids[i].iter().any(|id| all_reads[j].contains(id));
            if fusable {
                pairs.push((txns[i].name.clone(), txns[j].name.clone()));
            }
        }
    }
    pairs
}

/// Intent: Shared peephole optimizer that works at the AST level.
pub fn peephole_optimize_program(items: &[TopLevel]) -> Vec<TopLevel> {
    items.to_vec()
}

fn collect_assignments(body: &[Statement], out: &mut Vec<String>) {
    for stmt in body {
        match stmt {
            Statement::Assign(lhs, _) => {
                if let Expr::Identifier(name) = lhs {
                    out.push(name.clone());
                }
            }
            Statement::Guarded(_, stmts) => collect_assignments(stmts, out),
            _ => {}
        }
    }
}

fn reads_variable_general(body: &[Statement], var: &str) -> bool {
    for stmt in body {
        match stmt {
            Statement::Assign(_, expr) => {
                let mut ids = std::collections::HashSet::new();
                collect_expr_identifiers(expr, &mut ids);
                if ids.contains(var) {
                    return true;
                }
            }
            Statement::Guarded(cond, stmts) => {
                let mut ids = std::collections::HashSet::new();
                collect_expr_identifiers(cond, &mut ids);
                if ids.contains(var) || reads_variable_general(stmts, var) {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

fn writes_variable_general(body: &[Statement], var: &str) -> bool {
    for stmt in body {
        match stmt {
            Statement::Assign(lhs, _) => {
                if let Expr::Identifier(name) = lhs {
                    if name == var {
                        return true;
                    }
                }
            }
            Statement::Guarded(_, stmts) => {
                if writes_variable_general(stmts, var) {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

/// A bitmask-based dirty flag set for the `trg` reactive system.
/// Each bit corresponds to a variable in the dependency graph's topological order.
/// Supports marking, testing, and clearing individual flags, as well as
/// marking all downstream dependents of a given variable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DirtyFlags(pub u64);

impl DirtyFlags {
    /// Mark a variable at `index` as dirty.
    pub fn mark(&mut self, index: usize) {
        self.0 |= 1u64 << index;
    }

    /// Check if a variable at `index` is dirty.
    pub fn is_set(&self, index: usize) -> bool {
        (self.0 & (1u64 << index)) != 0
    }

    /// Clear a variable at `index` (mark as clean).
    pub fn clear(&mut self, index: usize) {
        self.0 &= !(1u64 << index);
    }

    /// Mark all variables in `downstream` as dirty.
    pub fn mark_downstream(&mut self, downstream: &[usize]) {
        for &idx in downstream {
            self.mark(idx);
        }
    }

    /// Merge another DirtyFlags into this one (bitwise OR).
    pub fn merge(&mut self, other: &DirtyFlags) {
        self.0 |= other.0;
    }

    /// Check if any flag is set.
    pub fn any(&self) -> bool {
        self.0 != 0
    }

    /// Check if no flag is set.
    pub fn none(&self) -> bool {
        self.0 == 0
    }

    /// Return the raw bitmask.
    pub fn bits(&self) -> u64 {
        self.0
    }
}

/// Intent: Tracks guard dependencies for pre-computation caching.
/// Allows backends to pre-compute guard conditions that depend on state variables.
#[derive(Debug, Clone)]
pub struct GuardTracker {
    pub var_to_guards: std::collections::HashMap<String, std::collections::HashSet<String>>,
    pub guard_to_vars: std::collections::HashMap<String, Vec<String>>,
    pub state_vars: Vec<String>,
}

impl GuardTracker {
    pub fn new() -> Self {
        Self {
            var_to_guards: std::collections::HashMap::new(),
            guard_to_vars: std::collections::HashMap::new(),
            state_vars: Vec::new(),
        }
    }

    pub fn register_guard(&mut self, guard_name: &str, dependencies: Vec<String>) {
        for dep in &dependencies {
            self.var_to_guards
                .entry(dep.clone())
                .or_default()
                .insert(guard_name.to_string());
        }
        self.guard_to_vars
            .insert(guard_name.to_string(), dependencies);
    }

    pub fn guard_dependencies(&self, guard_name: &str) -> Option<&Vec<String>> {
        self.guard_to_vars.get(guard_name)
    }

    pub fn all_state_vars(&self) -> &[String] {
        &self.state_vars
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ast::{Contract, Expr, StateDecl, Type};

    fn swan_song_txn() -> TopLevel {
        // mandelbrot pattern: `escapes = nesc` binds the let to a state field;
        // the hoisted swan song `PrintLn!(nesc)` must be remapped to `escapes`.
        TopLevel::Transaction(Transaction {
            variadic_param: None,
            name: "mb".to_string(),
            is_reactive: true,
            is_async: false,
            type_params: vec![],
            parameters: vec![],
            output_type: None,
            outputs: vec![],
            contract: Contract {
                pre_condition: Expr::Bool(true),
                post_condition: Expr::Bool(true),
                watchdog: None,
                explicit: false,
                span: None,
                post_authority: false,
            },
            body: vec![
                Statement::Assign(
                    Expr::Identifier("escapes".into()),
                    Expr::Identifier("nesc".into()),
                ),
                Statement::Guarded(
                    Expr::Bool(true),
                    vec![Statement::EndProgram(Some(Expr::Call(
                        "PrintLn!".into(),
                        vec![Expr::Identifier("nesc".into())],
                        None,
                    )))],
                ),
            ],
            metadata: HashMap::new(),
            derivation: None,
            modifiers: vec![],
            span: None,
            doc: None,
        })
    }

    fn top_level_let(name: &str) -> TopLevel {
        TopLevel::Statement(Box::new(Statement::Let {
            name: name.to_string(),
            names: vec![],
            ty: Some(Type::int()),
            expr: Some(Expr::Decimal(0)),
            modifiers: vec![],
        }))
    }

    #[test]
    fn test_build_swan_songs_remaps_top_level_let_field() {
        // Phase 1b regression: the state-field set backing the swan-song hoist
        // must include top-level `let` declarations (parsed as
        // TopLevel::Statement(Let)), matching the backend field_index_map keys.
        // The old StateDecl-only set dropped `escapes`, so the let-to-field
        // remap silently treated `nesc` as a local and left it un-remapped.
        let items = vec![
            top_level_let("count"),
            top_level_let("bound"),
            top_level_let("escapes"),
            swan_song_txn(),
        ];
        let songs = build_swan_songs(&items, None);
        let (_, hoist) = songs.get("mb").expect("mb swan song must exist");
        let song = &hoist[0];
        let Statement::Expression(Expr::Call(_, args, _)) = &song[0] else {
            panic!("hoisted swan song should be an Expression call");
        };
        assert!(
            matches!(&args[0], Expr::Identifier(n) if n == "escapes"),
            "top-level let state field must enable remap: {:?}",
            args[0]
        );
    }

    #[test]
    fn test_collect_state_fields_matches_build_field_index() {
        // Both StateDecl (legacy) and top-level let are valid state fields —
        // the backend's build_field_index accepts both (llvm/mod.rs), so the
        // hoist's field set must too. A StateDecl-only set is a latent remap bug.
        let items = vec![
            top_level_let("bound"),
            TopLevel::StateDecl(StateDecl {
                name: "count".to_string(),
                ty: Type::int(),
                span: None,
            }),
        ];
        let fields = crate::analysis::loop_shape::collect_state_fields(&items);
        assert!(fields.contains("count"));
        assert!(fields.contains("bound"));
    }

    #[test]
    fn test_dirty_flags_mark_and_is_set() {
        let mut df = DirtyFlags::default();
        assert!(!df.is_set(0));
        assert!(!df.is_set(5));
        df.mark(0);
        assert!(df.is_set(0));
        assert!(!df.is_set(5));
        df.mark(5);
        assert!(df.is_set(0));
        assert!(df.is_set(5));
    }

    #[test]
    fn test_dirty_flags_clear() {
        let mut df = DirtyFlags::default();
        df.mark(0);
        df.mark(1);
        df.mark(2);
        assert!(df.is_set(1));
        df.clear(1);
        assert!(df.is_set(0));
        assert!(!df.is_set(1));
        assert!(df.is_set(2));
        df.clear(0);
        df.clear(2);
        assert!(df.none());
    }

    #[test]
    fn test_dirty_flags_mark_downstream() {
        let mut df = DirtyFlags::default();
        df.mark_downstream(&[2, 4, 6]);
        assert!(!df.is_set(0));
        assert!(df.is_set(2));
        assert!(!df.is_set(3));
        assert!(df.is_set(4));
        assert!(df.is_set(6));
    }

    #[test]
    fn test_dirty_flags_merge() {
        let mut a = DirtyFlags::default();
        let b = DirtyFlags::default();
        a.mark(0);
        a.mark(2);
        a.merge(&b);
        assert!(a.is_set(0));
        assert!(a.is_set(2));
        assert!(!a.is_set(1));
        let mut b2 = DirtyFlags::default();
        b2.mark(1);
        b2.mark(3);
        a.merge(&b2);
        assert!(a.is_set(0));
        assert!(a.is_set(1));
        assert!(a.is_set(2));
        assert!(a.is_set(3));
    }

    #[test]
    fn test_dirty_flags_any_none() {
        let df = DirtyFlags::default();
        assert!(df.none());
        assert!(!df.any());
        let mut df2 = DirtyFlags::default();
        df2.mark(63);
        assert!(df2.any());
        assert!(!df2.none());
    }

    #[test]
    fn test_dirty_flags_bits() {
        let mut df = DirtyFlags::default();
        assert_eq!(df.bits(), 0);
        df.mark(0);
        assert_eq!(df.bits(), 1);
        df.mark(3);
        assert_eq!(df.bits(), 0b1001);
    }

    #[test]
    fn test_collect_expr_identifiers_identifier() {
        let mut ids = std::collections::HashSet::new();
        collect_expr_identifiers(&Expr::Identifier("x".to_string()), &mut ids);
        assert!(ids.contains("x"));
        assert_eq!(ids.len(), 1);
    }

    #[test]
    fn test_collect_expr_identifiers_binary_op() {
        let mut ids = std::collections::HashSet::new();
        let expr = Expr::BinaryOp(
            crate::ast::BinaryOpKind::Add,
            Box::new(Expr::Identifier("a".to_string())),
            Box::new(Expr::Identifier("b".to_string())),
        );
        collect_expr_identifiers(&expr, &mut ids);
        assert!(ids.contains("a"));
        assert!(ids.contains("b"));
        assert_eq!(ids.len(), 2);
    }

    #[test]
    fn test_collect_expr_identifiers_call() {
        let mut ids = std::collections::HashSet::new();
        let expr = Expr::Call(
            "f".to_string(),
            vec![
                Expr::Identifier("x".to_string()),
                Expr::Identifier("y".to_string()),
            ],
            None,
        );
        collect_expr_identifiers(&expr, &mut ids);
        assert!(ids.contains("x"));
        assert!(ids.contains("y"));
        assert_eq!(ids.len(), 2);
    }

    #[test]
    fn test_collect_assigned_identifiers_simple() {
        let body = vec![
            Statement::Assign(Expr::Identifier("x".to_string()), Expr::Decimal(1)),
            Statement::Assign(Expr::Identifier("y".to_string()), Expr::Decimal(2)),
        ];
        let ids = collect_assigned_identifiers(&body);
        assert!(ids.contains(&"x".to_string()));
        assert!(ids.contains(&"y".to_string()));
        assert_eq!(ids.len(), 2);
    }

    #[test]
    fn test_collect_module_metadata_merges_nodes() {
        // 2026-08-06 (accel plan): analyze_program surfaces module-level
        // `attr` metadata; multiple ModuleMetadata nodes merge, last wins.
        use crate::ast::PropertyValue;
        let mut m1 = std::collections::HashMap::new();
        m1.insert(
            "accel".to_string(),
            PropertyValue::Identifier("try_all".into()),
        );
        let mut m2 = std::collections::HashMap::new();
        m2.insert(
            "accel".to_string(),
            PropertyValue::Identifier("force".into()),
        );
        m2.insert(
            "target".to_string(),
            PropertyValue::Identifier("spirv".into()),
        );
        let items = vec![TopLevel::ModuleMetadata(m1), TopLevel::ModuleMetadata(m2)];
        let merged = collect_module_metadata(&items);
        assert_eq!(merged.len(), 2);
        assert!(
            matches!(merged.get("accel"),
            Some(PropertyValue::Identifier(s)) if s == "force"),
            "last ModuleMetadata node must win"
        );
        assert!(matches!(merged.get("target"),
            Some(PropertyValue::Identifier(s)) if s == "spirv"));
    }
}

#[cfg(test)]
mod liveness_oracle_tests {
    use super::*;

    /// The HIR and AST liveness analyses must agree. Debug builds and
    /// explicit audits check this while compiling the full program.
    /// This pins the invariant on a small program with the shapes that
    /// `lib/std/os/dir.bv` uses: calls inside `let`, inside a `when` block, and
    /// in a `term`, plus a self-recursive txn.
    #[test]
    fn hir_and_ast_defn_liveness_agree() {
        let src = "\
defn leaf(p: Int) [p >= 0][term >= 0] -> Int { term p; };
export defn mid(p: Int) [p >= 0][term >= 0] -> Int {
    let a: Int = leaf(p);
    when a > 0 { term leaf(a); };
    term a;
};
txn walker(n: Int, acc: Int) [n >= 0 && acc >= 0][acc >= 0] -> Int {
    when n == 0 { term acc; };
    term walker(n - 1, mid(acc));
};
node sink() [true][n >= 0] {
    let n: Int = walker(3, 1);
    term;
};
";
        let (items, universe) =
            crate::library::parse_and_check("<liveness-test>", src).expect("parse_and_check");
        let hir = build_hir(&items, Some(&universe));

        let ast = crate::analysis::defn_liveness::DefnLiveness::build(&items);
        let h = crate::hir::defn_liveness::DefnLiveness::build(&hir);
        assert_eq!(
            h.keep_all, ast.keep_all,
            "keep_all drift between HIR and AST liveness"
        );
        if ast.keep_all {
            return;
        }
        let mut only_ast: Vec<&String> = ast.live.difference(&h.live).collect();
        let mut only_hir: Vec<&String> = h.live.difference(&ast.live).collect();
        only_ast.sort();
        only_hir.sort();
        assert!(
            only_ast.is_empty() && only_hir.is_empty(),
            "HIR/AST defn-liveness drift\n  AST only: {only_ast:?}\n  HIR only: {only_hir:?}"
        );
    }
}

#[cfg(test)]
mod analysis_audit_tests {
    use super::{check_reclamation, select_analysis};
    use crate::analysis::reclamation::ReclamationPlan;

    #[test]
    #[should_panic(expected = "HIR/AST defn-liveness drift")]
    fn differing_keep_all_is_not_masked_by_equal_live_sets() {
        let _ = select_analysis(
            true,
            true,
            "defn-liveness",
            || (["caller"], true),
            || (["caller"], false),
        );
    }

    #[test]
    #[should_panic(expected = "HIR/AST reclamation-plan drift")]
    fn audit_rejects_an_unjustified_entry_region() {
        let ast = ReclamationPlan::default();
        let mut h = ast.clone();
        h.entry_region = !ast.entry_region;
        check_reclamation(&h, &ast, true, None);
    }

    #[test]
    fn diagnostic_only_dump_distinguishes_plans_and_skips_agreement() {
        let dir = tempfile::tempdir().unwrap();
        let ast = ReclamationPlan::default();
        let mut h = ast.clone();
        check_reclamation(&h, &ast, true, Some(dir.path()));
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
        h.entry_region = !ast.entry_region;
        check_reclamation(&h, &ast, false, Some(dir.path()));
        for (file, plan) in [("left.json", h), ("right.json", ast)] {
            assert_eq!(
                std::fs::read_to_string(dir.path().join(file)).unwrap(),
                format!("{plan:#?}")
            );
        }
    }
}

#[cfg(all(test, debug_assertions))]
mod checked_hir_revision_tests {
    use super::*;

    fn parse(src: &str) -> Vec<TopLevel> {
        let tokens = crate::lexer::tokenize(src).expect("tokenize");
        let mut parser = crate::parser::Parser::new(tokens, src);
        parser.parse_program().expect("parse")
    }

    fn params() -> AnalysisParams<'static> {
        AnalysisParams {
            optimize: false,
            min_width: 4,
            type_universe: None,
            accel_mode: None,
            fact_context: crate::hir::FactContext::default(),
        }
    }

    #[test]
    fn only_audits_run_both_analyses() {
        for (hir, audit, expected) in [
            (true, false, (1, 0)),
            (false, false, (0, 1)),
            (true, true, (1, 1)),
            (false, true, (0, 1)),
        ] {
            let (mut h, mut a) = (0, 0);
            let result = select_analysis(
                hir,
                audit,
                "probe",
                || {
                    h += 1;
                    42
                },
                || {
                    a += 1;
                    42
                },
            );
            assert_eq!(result, 42);
            assert_eq!((h, a), expected);
        }
    }

    #[test]
    #[should_panic(expected = "HIR/AST dependency-graph drift")]
    fn empty_success_cannot_mask_dependency_cycle() {
        select_analysis(
            true,
            true,
            "dependency-graph",
            || Ok(()),
            || Err(vec!["cycle"]),
        )
        .unwrap();
    }

    #[test]
    fn matching_prebuilt_hir_is_accepted() {
        let items = parse("defn f(x: Int) -> Int { term x; };");
        let hir = build_hir(&items, None);
        let analysis = analyze_program_with_hir(&items, hir, params());
        assert!(analysis.hir.callables.iter().any(|c| c.name == "f"));
    }

    #[test]
    #[should_panic(expected = "HIR/AST tail-loop drift")]
    fn stale_loop_plan_cannot_bypass_cleanup() {
        let items = parse("defn f(n: Int) -> Int { defer { let x: Int = 1; }; term f(n); };");
        let hir = build_hir(&items, None);
        let mut analysis = analyze_program_with_hir(&items, hir, params());
        analysis.verify_tail_plans(&items);
        assert!(analysis.tail_loop.defns.insert("f".into()));
        analysis.verify_tail_plans(&items);
    }

    #[test]
    #[should_panic(expected = "does not match the current AST revision")]
    fn stale_prebuilt_hir_is_rejected() {
        let items = parse("defn f(x: Int) -> Int { term x; };");
        let mut hir = build_hir(&items, None);
        hir.callables[0].name.push_str("_stale");
        let _ = analyze_program_with_hir(&items, hir, params());
    }
}
