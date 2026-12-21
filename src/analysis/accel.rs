//! Accel analysis — GPU-deferral eligibility, cost, and decision (SPEC §9.7).
//!
//! Frontend-driven dispatch: computed once in `analyze_program`, stored in
//! `AnalysisResults.accel`, consumed by the LLVM backend as a deterministic
//! switch. The backend never re-derives these decisions (it has no `accel`
//! knowledge by design — see docs/plans/2026-08-06-accel-gpu-offload.md).
//!
//! Policy (compiler mode `--accel=<value>`, 2026-11-08 attr plan):
//!   - absent            → TryKeyword: only `accel`-keyword bodies, try mode
//!   - `try-all`         → every eligible body is a candidate, try mode
//!   - `force`           → keyword bodies MUST offload (strict)
//!   - `try-all-force`   → every body tried; keyword bodies forced
//! `.abv` files default to `try-all` (the extension is the GPU intent).
//!
//! Try mode: speedup must be verified (static crossover for known N, else a
//! runtime probe). Any miss is a silent CPU fallback with a remark. Force mode:
//! eligibility must prove (compile error otherwise), the speedup gate is
//! skipped, and a missing GPU at runtime is an error — never a silent fallback.
//!
//! Eligibility is a proof obligation, not a heuristic. The proof covers:
//! bound (`[i < N]`), write disjointness (array writes affine in `i`), flat
//! value types (resolved through the TypeUniverse, never by name — rules 14/18),
//! and purity (no observable/FFI side effects in kernel statements).

use crate::ast::*;
use crate::type_universe::TypeUniverse;
use crate::type_universe::operators::protocol_category;
use std::collections::{HashMap, HashSet};

/// Offload policy selected by the compiler (`--accel=<value>`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccelMode {
    /// Absent: only `accel`-keyword bodies, try mode.
    TryKeyword,
    /// `try-all`: every body, try mode.
    TryAll,
    /// `force`: keyword bodies, force mode.
    Force,
    /// `try-all-force`: every body tried; keyword bodies forced.
    TryAllForce,
}

impl AccelMode {
    /// Whether a keyword-marked body is a candidate under this mode.
    fn targets_marked(self) -> bool {
        matches!(
            self,
            AccelMode::TryKeyword | AccelMode::Force | AccelMode::TryAllForce
        )
    }

    /// Whether ALL bodies are candidates under this mode.
    fn targets_all(self) -> bool {
        matches!(self, AccelMode::TryAll | AccelMode::TryAllForce)
    }

    /// Whether a keyword-marked body is forced (not merely tried).
    fn forces_marked(self) -> bool {
        matches!(self, AccelMode::Force | AccelMode::TryAllForce)
    }
}

/// Per-body offload decision the backend consumes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccelDecision {
    /// Dispatch to GPU unconditionally (static crossover passed, or force).
    Gpu,
    /// Runtime N — emit both paths + the auto-tuning probe.
    Probe,
    /// Try-mode miss: ineligible or unverifiable speedup → CPU + remark.
    Cpu,
}

/// The proven kernel structure of one candidate body.
#[derive(Debug, Clone)]
pub struct KernelShape {
    /// Virtual work-item index bound by `[i < N]`.
    pub index_var: String,
    /// The work-item count expression `N` (may be runtime-determined).
    pub count_expr: Option<Expr>,
    /// Statements proven safe to offload.
    pub kernel_stmts: Vec<Statement>,
    /// Statements that stay on the CPU path (loop control, observables).
    pub host_stmts: Vec<Statement>,
    /// Array state fields read by the kernel (shared, coalesced-friendly).
    pub read_buffers: Vec<String>,
    /// Array state fields written per work-item slot.
    pub write_buffers: Vec<String>,
    /// Read-only scalar state/const fields consumed by the kernel.
    pub scalar_ins: Vec<String>,
    /// Eligibility proof result.
    pub eligible: bool,
    /// Ineligibility evidence (optimization remarks).
    pub reasons: Vec<String>,
    /// 2D dispatch width (plan 2026-08-31-gpu-next §2b): when the body
    /// decomposes the work-item id row/col style (`i >> k`, `i & (2^k - 1)`),
    /// the kernel reconstructs `i = gid.y * cols + gid.x` and launchers may
    /// dispatch a 2D grid. None = plain 1D. Reconstruction is correct under
    /// ANY launch shape that covers the total count, so 1D launchers stay
    /// sound (flat: gid.y is always 0 and gid.x spans the count).
    pub work_cols: Option<u64>,
    /// Cooperative row reduction (plan 2026-09-01-cooperative-row-kernels):
    /// a `foreach k in 0..K` whose body is a float mul-add into a local
    /// accumulator (`acc = acc + f1[..k..] * f2[..k..]`) is a dot-product
    /// reduction. The backend lowers it lane-cooperatively: strided
    /// accumulation + OpGroupNonUniformFAdd + one store per row. Holds the
    /// loop END expression (K — resolved at emission).
    pub reduction: Option<ReductionInfo>,
    /// 2026-09-20 (M2 deferred normalizer): a division by a loop-completed
    /// scalar that can be deferred past the consumer's accumulation. Enables
    /// chain fusion (M3) by removing the normalization barrier between
    /// softmax and its consumer.
    pub deferred_normalize: Option<DeferredNormalization>,
    /// 2026-11-06 (§12 W3/W3.1): the fold idiom lane — structure
    /// (`detect_idiom_fold`) + geometry (const fold length % 32) + the
    /// gate-3 numeric license (Int: wrapping add/mul and min/max are
    /// exactly associative). Computed ONCE by the analysis; every backend
    /// consumer (blob emitter, dispatch wrapper, plan) reads this field —
    /// the frontend-decides-once pillar.
    pub idiom_lane: bool,
    /// 2026-11-08 (P1): the node declared `approx` — its numeric result may
    /// deviate within FP rounding, which licenses float fold reassociation
    /// (gate 3). `exact` is the asserting inverse (precise sequential
    /// required). Neither = precise default; the why-not text names both.
    pub approx_declared: bool,
    /// 2026-11-08 (P1): the node declared `exact` — float folds must not be
    /// reassociated (the parallel lane is suppressed). Int folds are
    /// unaffected (wrapping add/mul and min/max are exact in any order).
    pub exact_declared: bool,
}

/// The inner-loop length expression of a recognized dot-product reduction.
#[derive(Debug, Clone)]
pub struct ReductionInfo {
    /// The foreach END expression (e.g. `Identifier("K")`).
    pub inner: crate::ast::Expr,
    /// 2026-09-17 (M2a): Dot = the mul-add fold (gemv); Softmax = the
    /// three-phase row softmax (max → exp-sum → normalize). The lowering
    /// branches on this; the detection is structural either way.
    pub kind: ReductionKind,
    /// Dot: row (`a[i*K+k]`) and col (`x[k]`) sources. Softmax: the row
    /// source. Filled by the detectors; empty when not applicable.
    pub row_buf: String,
    pub col_buf: String,
    /// Dot: the single write target (`y[i]`). Softmax: the result buffer.
    pub out_buf: String,
    /// 2026-11-08 (seq-loop decision): the matched foreach carries `seq` —
    /// the declared iteration order is part of the observable semantics.
    /// For float folds the accumulation order is observable (rounding), so
    /// the reassociating lane is suppressed. Integer folds are
    /// order-independent; `seq` is redundant there.
    pub seq: bool,
    /// 2026-11-08 (per-foreach numeric pair): the fold's own `approx`
    /// declaration. Overrides the node-level pair for THIS fold.
    pub foreach_approx: bool,
    /// The fold's own `exact` declaration (pins this fold's sequential
    /// evaluation; overrides a node-level `approx`).
    pub foreach_exact: bool,
    /// 2026-12-17 (parallel-foreach): the matched foreach is the standalone
    /// `parallel` keyword. The author asserts iteration order is not
    /// observable; for a float fold this implies `approx` (reassociation is
    /// licensed) and suppresses a `seq` pin. Int folds are already exact in
    /// any order.
    pub foreach_parallel: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReductionKind {
    Dot,
    Softmax,
    /// 2026-11-06 (§12 idiom lane, W3): the hand-written associative sum
    /// fold — `acc = acc + buf[k]` in a single-statement foreach. The
    /// hardware consumer is the subgroup reduce (`GroupNonUniformIAdd`
    /// via `SubgroupIAdd#`); the numeric license (gate 3) is exactness:
    /// Int wraps (`add i64`, no nsw), so reassociation is exact. Float
    /// folds stay unlicensed until a numeric contract exists.
    Sum,
    /// 2026-11-06 (§12 W3.1): the same fold shape with `*` — consumer
    /// `GroupNonUniformIMul` (`SubgroupIMul#`); Int wrapping mul is
    /// exactly associative, same license as Sum.
    Product,
    /// 2026-11-06 (§12 W3.1): `acc = Min#(acc, buf[k])` — consumer
    /// `GroupNonUniformSMin` (`SubgroupSMin#`); Int min is exactly
    /// associative.
    Min,
    /// 2026-11-06 (§12 W3.1): `acc = Max#(acc, buf[k])` — consumer
    /// `GroupNonUniformSMax` (`SubgroupSMax#`); Int max is exactly
    /// associative.
    Max,
}

/// 2026-09-20 (M2 deferred normalizer): the deferrable-normalize structure —
/// a division of array elements by a loop-completed scalar, in a trailing
/// foreach. The consumer (M3's fusion target) accumulates raw (unnormalized)
/// terms; one division after the loop.
///
/// Proof obligations (all structural, checked by `detect_deferred_normalizer`):
/// 1. `denominator` is self-additively accumulated in exactly ONE foreach
///    (`den = den + e` — the associative/commutative merge), initialized to 0
///    before that loop.
/// 2. `denominator` is single-writer: no other statement assigns it.
/// 3. The normalize foreach trails the accumulator loop and every body
///    statement is `out[..v..] = <numerator> / den` with a numerator that
///    does not read `den` (no circularity) — division is the only effect.
///
/// This is the property the PTX deferred-region path and M3 chain fusion
/// consume: the normalize tail is a linear finalize, so a downstream
/// accumulation may absorb the raw numerator and divide once at the end.
#[derive(Debug, Clone)]
pub struct DeferredNormalization {
    /// The denominator variable name (e.g. `l` in the softmax pattern).
    pub denominator: String,
    /// The accumulator buffer the numerator reads, when the numerator is a
    /// plain element read (`acc[..d..]`); empty when the numerator is a
    /// computed expression (e.g. the row-softmax `Exp#(row[..c..] - m)`).
    pub acc_buf: String,
    /// The output buffer the normalize pass writes (e.g. `a_out`).
    pub out_buf: String,
    /// The normalize foreach's loop variable (e.g. `d`).
    pub normalize_var: String,
    /// The normalize foreach's range END expression (resolved at emission).
    pub normalize_end: Expr,
    /// 2026-09-30 (KernelPlan Phase 1b): the REDUCTION span — the range END
    /// of the loop that accumulates `denominator` (the `j`/KV length). The
    /// plan needs this fact; it was previously only known to the backend's
    /// richer `detect_deferred_region`.
    pub reduce_end: Expr,
}

impl ReductionInfo {
    /// The Dot-shape constructor (the 2026-09-01 cooperative form).
    pub fn dot(inner: crate::ast::Expr) -> Self {
        Self {
            inner,
            kind: ReductionKind::Dot,
            row_buf: String::new(),
            col_buf: String::new(),
            out_buf: String::new(),
            seq: false,
            foreach_approx: false,
            foreach_exact: false,
            foreach_parallel: false,
        }
    }
}

/// One analyzed candidate body, keyed by transaction name.
#[derive(Debug, Clone)]
pub struct AccelEntry {
    pub mode: AccelMode,
    /// True when this body is force mode (keyword-marked under force policy).
    pub forced: bool,
    pub shape: KernelShape,
    pub decision: AccelDecision,
}

/// State-field facts extracted from the program.
pub(crate) struct ProgramInfo {
    /// All state field names (scalar + array).
    pub(crate) state_fields: HashSet<String>,
    /// Array state field name → its full `Type::Vector` type.
    pub(crate) array_types: HashMap<String, Type>,
    /// `const Name = expr;` values (compile-time).
    pub(crate) consts: HashMap<String, Expr>,
    /// `const Name: Type = ...;` declared types.
    const_types: HashMap<String, Type>,
}

impl ProgramInfo {
    pub(crate) fn build(items: &[TopLevel]) -> ProgramInfo {
        let mut state_fields = HashSet::new();
        let mut array_types = HashMap::new();
        let mut consts = HashMap::new();
        let mut const_types = HashMap::new();
        for item in items {
            match item {
                TopLevel::StateDecl(s) => {
                    state_fields.insert(s.name.clone());
                    if let Type::Vector(_, _) = &s.ty {
                        array_types.insert(s.name.clone(), s.ty.clone());
                    }
                    // 2026-09-14 (Matrix type plan): shape-bearing Applied
                    // types (Matrix<T,R,C>) are also arrays.
                    if matches!(&s.ty, Type::Applied(..)) {
                        array_types.insert(s.name.clone(), s.ty.clone());
                    }
                }
                TopLevel::Statement(stmt) => {
                    if let Statement::Let { name, ty, expr, .. } = stmt.as_ref() {
                        state_fields.insert(name.clone());
                        if let Some(ty) = ty {
                            if matches!(ty, Type::Vector(..) | Type::Applied(..)) {
                                array_types.insert(name.clone(), ty.clone());
                            }
                        }
                    }
                }
                TopLevel::Constant(c) => {
                    consts.insert(c.name.clone(), c.expr.clone());
                    const_types.insert(c.name.clone(), c.ty.clone());
                }
                _ => {}
            }
        }
        ProgramInfo {
            state_fields,
            array_types,
            consts,
            const_types,
        }
    }

    /// Flatness of a referenced array: look up its declared type (state or
    /// const) and prove the element type is a flat scalar via the universe.
    fn array_is_flat(&self, name: &str, universe: &TypeUniverse) -> bool {
        let ty = self
            .array_types
            .get(name)
            .or_else(|| self.const_types.get(name));
        match ty {
            Some(Type::Vector(inner, _)) => is_flat_scalar(universe, inner),
            // 2026-09-14 (Matrix type plan): shape-bearing Applied type's
            // element is the first arg.
            Some(Type::Applied(_, args)) => {
                let elem = args.first().unwrap();
                is_flat_scalar(universe, elem)
            }
            Some(ty) => is_flat_scalar(universe, ty),
            None => false,
        }
    }
}

/// Flat scalar protocol categories: `Int`, `UInt`, `Float`, `Bool`,
/// `Char`. `String`/`Blob` and pointers are not flat and reject the kernel.
/// Resolved through the TypeUniverse (`protocol_category`), never by matching
/// type names (rules 14/18). `Bits(n)` is the sole physical primitive.
pub(crate) fn is_flat_scalar(universe: &TypeUniverse, ty: &Type) -> bool {
    match ty {
        Type::Bits(_) => true,
        Type::Vector(inner, _) => is_flat_scalar(universe, inner),
        _ => protocol_category(universe, ty).map_or(false, |cat| {
            matches!(cat.as_str(), "Int" | "UInt" | "Float" | "Bool" | "Char")
        }),
    }
}

/// The work-item bound conjunct of a precondition (2026-08-31, plan
/// abv-gpu-by-default): after stripping `beginprogram` markers, scan `&&`
/// conjunctions left-to-right for the first `identifier < N` conjunct. Host
/// predicates (`[phase == 1 && i < nb]`) gate the HOST firing and are not
/// part of the kernel bound.
fn work_item_bound(pre: &Expr) -> Option<(String, Expr)> {
    match strip_beginprogram(pre) {
        Expr::BinaryOp(BinaryOpKind::And, l, r) => {
            work_item_bound(l.as_ref()).or_else(|| work_item_bound(r.as_ref()))
        }
        Expr::BinaryOp(BinaryOpKind::Lt, left, right)
            if matches!(left.as_ref(), Expr::Identifier(_)) =>
        {
            match left.as_ref() {
                Expr::Identifier(s) => Some((s.clone(), right.as_ref().clone())),
                _ => unreachable!(),
            }
        }
        _ => None,
    }
}

/// Remove `Expr::BeginProgram` conjuncts from a precondition, returning the
/// remaining state expression (or `[true]` if only the marker is present).
/// An `accel` entry-loop (`[beginprogram && i < N]`) reads its bound from the
/// stripped form.
fn strip_beginprogram(pre: &Expr) -> Expr {
    match pre {
        Expr::BeginProgram => Expr::Bool(true),
        Expr::BinaryOp(BinaryOpKind::And, a, b) => {
            let a = strip_beginprogram(a);
            let b = strip_beginprogram(b);
            match (a, b) {
                (Expr::Bool(true), b) => b,
                (a, Expr::Bool(true)) => a,
                (a, b) => Expr::BinaryOp(BinaryOpKind::And, Box::new(a), Box::new(b)),
            }
        }
        other => other.clone(),
    }
}

/// True when the body increments `var` by a positive delta (`var = var + d`,
/// `var = var - d` decreasing). The accel node is a native counted loop — the
/// counter must advance so the loop terminates and the map is well-defined.
fn body_increments_counter(body: &[Statement], var: &str) -> bool {
    for stmt in body {
        if let Statement::Assign(lhs, rhs) = stmt {
            if let Expr::Identifier(n) = lhs {
                if n == var && is_self_increment(rhs, var) {
                    return true;
                }
            }
        }
    }
    false
}

/// `var = var ± delta` with a positive literal delta — the counted-loop
/// advance (Design A: `i = i + 1`).
fn is_self_increment(rhs: &Expr, var: &str) -> bool {
    match rhs {
        Expr::BinaryOp(BinaryOpKind::Add, a, b) => {
            (matches!(a.as_ref(), Expr::Identifier(v) if v == var)
                && const_delta(b).map_or(false, |d| d > 0))
                || (matches!(b.as_ref(), Expr::Identifier(v) if v == var)
                    && const_delta(a).map_or(false, |d| d > 0))
        }
        Expr::BinaryOp(BinaryOpKind::Sub, a, b) => {
            matches!(a.as_ref(), Expr::Identifier(v) if v == var)
                && const_delta(b).map_or(false, |d| d > 0)
        }
        _ => false,
    }
}

/// Constant integer value of an expression, if it is a literal.
fn const_delta(expr: &Expr) -> Option<i64> {
    match expr {
        Expr::Decimal(n) => Some(*n),
        Expr::Char(c) => Some(*c as i64),
        _ => None,
    }
}

/// Purity: kernel expressions must be pure arithmetic/data. Reject calls,
/// reflection, pointers, control flow, and any observable/FFI surface.
fn expr_is_pure(expr: &Expr) -> bool {
    match expr {
        Expr::Decimal(_)
        | Expr::Char(_)
        | Expr::Bool(_)
        | Expr::Float(_)
        | Expr::Quoted(_)
        | Expr::TaggedLiteral(_, _)
        | Expr::TaggedQuotedLiteral(_, _)
        | Expr::Identifier(_) => true,
        Expr::BinaryOp(_, l, r) => expr_is_pure(l) && expr_is_pure(r),
        Expr::UnaryOp(_, e) => expr_is_pure(e),
        // 2026-09-02 (plan 2026-09-02-graphics-ray-and-images): an
        // if-expression is pure selection — no side effects, deterministic
        // given its inputs. Both arms + the condition must be pure.
        Expr::If(c, t, e) => {
            expr_is_pure(c) && expr_is_pure(t) && e.as_deref().map(expr_is_pure).unwrap_or(true)
        }
        // `match cond { true => …, false => … }` and
        // `match value { <decimal> => …, _ => … }` — the two-way selection
        // forms the SPIR-V kernel surface lowers. Guards or other patterns
        // are rejected at emission; purity here mirrors that surface.
        Expr::Match(_, _) => match_is_pure(expr),
        Expr::Index(a, i) => expr_is_pure(a) && expr_is_pure(i),
        Expr::Cast(e, _) => expr_is_pure(e),
        Expr::Tuple(items) => items.iter().all(expr_is_pure),
        Expr::List(items) => items.iter().all(expr_is_pure),
        // 2026-09-01 (plan 2026-09-01-cooperative-row-kernels): the subgroup
        // reduction is a pure fixed-shape tree over the subgroup — no
        // observable side effects, deterministic per run. The invocation-id
        // builtins are pure reads too.
        Expr::Call(name, args, _) if call_is_pure(name) => args.iter().all(expr_is_pure),
        _ => false,
    }
}

fn match_is_pure(expr: &Expr) -> bool {
    let Expr::Match(s, arms) = expr else {
        return false;
    };
    let patterns_supported = arms.iter().all(|arm| {
        matches!(
            arm.pattern,
            crate::ast::Pattern::Literal(Expr::Bool(_)) | crate::ast::Pattern::Wildcard
        )
    }) || matches!(arms.as_slice(), [first, second] if
        matches!(
            first.pattern,
            crate::ast::Pattern::Literal(Expr::Decimal(_))
        ) && matches!(second.pattern, crate::ast::Pattern::Wildcard));
    expr_is_pure(s)
        && patterns_supported
        && arms
            .iter()
            .all(|arm| arm.guard.is_none() && expr_is_pure(&arm.body))
}

fn call_is_pure(name: &str) -> bool {
    matches!(name, "SubgroupFAdd#" | "SubgroupFMul#" | "SubgroupIAdd#" | "SubgroupIMul#" | "SubgroupSMin#" | "SubgroupSMax#" | "SubgroupFMax#" | "SubgroupFMin#" | "ShuffleDown#" | "ShuffleXor#" | "SubgroupBallot#" | "SubgroupBroadcast#" | "Fma#" | "Max#" | "Min#" | "GetGlobalId#" | "GetLocalId#" | "Exp#" | "Sqrt#" | "Fabs#")
        // 2026-10-01 (plan 2026-10-01-atomic-element-rmw.md): the
        // element-addressed atomic family — order-nondeterministic
        // BY CONTRACT (the author named an atomic); offload-safe.
        // The FAMILY shape, not per-op names (the family grows;
        // unknown At ops error loudly at the lane dispatchers).
        || (name.starts_with("Atomic") && name.ends_with("At#"))
}

/// Shared context for the kernel proof: the work-item index, the program's
/// state-field facts, and the ineligibility-evidence sink (remarks).
struct KernelCtx<'a> {
    index_var: &'a str,
    info: &'a ProgramInfo,
    reasons: &'a mut Vec<String>,
}

/// Outputs of the kernel/host partition.
struct PartitionOut {
    kernel: Vec<Statement>,
    host: Vec<Statement>,
    locals: HashSet<String>,
}

/// Partition a body into kernel statements (proven offloadable) and host
/// statements (CPU: loop control, observables). Records the disjoint-write
/// proof and rejects cross-work-item array writes.
fn partition(body: &[Statement], ctx: &mut KernelCtx<'_>) -> PartitionOut {
    let mut out = PartitionOut {
        kernel: Vec::new(),
        host: Vec::new(),
        locals: HashSet::new(),
    };
    for stmt in body {
        if stmt_is_kernel(stmt, ctx, &mut out.locals) {
            out.kernel.push(stmt.clone());
        } else {
            out.host.push(stmt.clone());
        }
    }
    out
}

/// Whether a single statement is offloadable. Host statements (loop counters,
/// term/exit/rollback, when/gate, observables, non-affine scalar writes) fall
/// through to `host`. A cross-work-item array write is NOT host material — it
/// is an ineligibility, recorded in `ctx.reasons`.
fn stmt_is_kernel(stmt: &Statement, ctx: &mut KernelCtx<'_>, locals: &mut HashSet<String>) -> bool {
    match stmt {
        Statement::Let { name, expr, .. } => {
            if let Some(e) = expr {
                if expr_is_pure(e) {
                    locals.insert(name.clone());
                    return true;
                }
            }
            false
        }
        Statement::Assign(lhs, rhs) => assign_is_kernel(lhs, rhs, ctx, locals),
        Statement::Guarded(cond, body) => {
            if !expr_is_pure(cond) {
                return false;
            }
            !body.is_empty() && body.iter().all(|s| stmt_is_kernel(s, ctx, locals))
        }
        Statement::Block(b) => !b.is_empty() && b.iter().all(|s| stmt_is_kernel(s, ctx, locals)),
        // 2026-08-31 (VITRIOL GEMM comparison, M1): a bounded `foreach k in
        // start..end` is a loop-private reduction — the loop variable is a
        // PRIVATE scalar (added to locals: the body's assignments to it and
        // to outer local accumulators obey the same purity rules), the range
        // bounds are pure, and the body obeys every existing rule. The loop
        // itself adds no cross-work-item state: each invocation runs its own
        // copy. Non-range collections (heaps) stay host-side.
        Statement::Foreach {
            item, list, body, ..
        } => {
            let Expr::Range { start, end, .. } = list.as_ref() else {
                ctx.reasons.push(format!(
                    "foreach over a non-range collection — kernel loops \
                     iterate `start..end` ranges only"
                ));
                return false;
            };
            let errors_before = ctx.reasons.len();
            let mut inner = locals.clone();
            inner.insert(item.clone());
            let ok = expr_is_pure(start)
                && expr_is_pure(end)
                && !body.is_empty()
                && body.iter().all(|s| stmt_is_kernel(s, ctx, &mut inner));
            if !ok && ctx.reasons.len() == errors_before {
                if body_writes_local(body, locals) {
                    ctx.reasons
                        .push(crate::hir::accel::FOREACH_WRITES_LOCAL_ERROR.to_string());
                }
            }
            ok
        }
        _ => false,
    }
}

/// One assignment's eligibility. Array writes must target a state array at a
/// slot linear in the work-item index (disjointness). Scalar writes are kernel
/// only when the scalar is a body-local temporary; state-scalar writes (loop
/// counters, bookkeeping) belong to the CPU host.
fn assign_is_kernel(
    lhs: &Expr,
    rhs: &Expr,
    ctx: &mut KernelCtx<'_>,
    locals: &mut HashSet<String>,
) -> bool {
    match lhs {
        Expr::Index(arr, idx) => index_write_is_kernel(arr, idx, rhs, ctx),
        Expr::Identifier(name) => {
            !ctx.info.state_fields.contains(name) && locals.contains(name) && expr_is_pure(rhs)
        }
        _ => false,
    }
}

/// Eligibility of one array-slot write. Purity and target checks are local;
/// cross-work-item disjointness is proved jointly after partitioning so every
/// pair of potentially aliasing stores is checked together.
fn index_write_is_kernel(arr: &Expr, idx: &Expr, rhs: &Expr, ctx: &mut KernelCtx<'_>) -> bool {
    if !expr_is_pure(rhs) {
        return false;
    }
    let arr_name = match arr {
        Expr::Identifier(n) => n.clone(),
        _ => return false,
    };
    if !ctx.info.state_fields.contains(&arr_name) {
        ctx.reasons
            .push(format!("write to non-state array '{}'", arr_name));
        return false;
    }
    if !expr_is_pure(idx) {
        ctx.reasons.push(format!(
            "cross-work-item array write: '{}[{}]' index is not a pure arithmetic expression",
            arr_name, idx
        ));
        return false;
    }
    true
}

/// Prove the whole kernel and collect its buffer contracts.
// pub(crate): ProgramInfo is module-internal — visibility must not
// exceed the parameter type (private_interfaces lint).
pub(crate) fn prove_kernel_pub(
    name: &str,
    body: &[Statement],
    contract: &Contract,
    info: &ProgramInfo,
    universe: &TypeUniverse,
    items: &[TopLevel],
) -> KernelShape {
    // Callers without txn modifiers (tests, ad-hoc probes): precise default
    // (neither `approx` nor `exact`).
    prove_kernel(name, body, contract, info, universe, items, false, false)
}

fn prove_kernel(
    name: &str,
    body: &[Statement],
    contract: &Contract,
    info: &ProgramInfo,
    universe: &TypeUniverse,
    items: &[TopLevel],
    approx_declared: bool,
    exact_declared: bool,
) -> KernelShape {
    let mut reasons = Vec::new();
    let mut shape = KernelShape {
        index_var: String::new(),
        count_expr: None,
        kernel_stmts: Vec::new(),
        host_stmts: Vec::new(),
        read_buffers: Vec::new(),
        write_buffers: Vec::new(),
        scalar_ins: Vec::new(),
        eligible: false,
        reasons: Vec::new(),
        work_cols: None,
        reduction: None,
        deferred_normalize: None,
        idiom_lane: false,
        approx_declared,
        exact_declared,
    };

    // 1. Bound: the contract precondition must CONTAIN an `[i < N]` conjunct
    //    where `i` is a REAL state counter that the body increments (Design A
    //    — no virtual variables; the user declares `let i: Int = 0;` and
    //    writes `i = i + 1`). `beginprogram` entry markers are stripped, and
    //    any other host predicate in a conjunction (`[phase == 1 && i < nb]`)
    //    gates the HOST firing — it does not change the kernel bound, so the
    //    first `identifier < N` conjunct is the work-item count.
    //    2026-08-31 (plan abv-gpu-by-default): generalized from bare/`beginprogram`
    //    forms to any conjunction — phase-gated kernels were rejected as
    //    "requires a work-item bound precondition".
    let (index_var, count_expr) = match work_item_bound(&contract.pre_condition) {
        Some((i, n)) => (i, Some(n)),
        None => {
            reasons.push(format!(
                "accel '{}' requires a work-item bound precondition '[i < N]' over a real counter 'i'",
                name
            ));
            shape.reasons = reasons;
            return shape;
        }
    };
    if !info.state_fields.contains(&index_var) {
        reasons.push(format!(
            "accel '{}' bound variable '{}' is not a state counter — declare 'let {}: Int = 0;' and increment it in the body",
            name, index_var, index_var
        ));
        shape.reasons = reasons;
        return shape;
    }
    if !body_increments_counter(body, &index_var) {
        reasons.push(format!(
            "accel '{}' bound counter '{}' is never incremented ('{} = {} + 1') — the node would not terminate",
            name, index_var, index_var, index_var
        ));
        shape.reasons = reasons;
        return shape;
    }
    shape.index_var = index_var.clone();
    shape.count_expr = count_expr;

    // 2/4. Partition + purity + disjoint writes.
    let PartitionOut { kernel, host, .. } = {
        let mut ctx = KernelCtx {
            index_var: &index_var,
            info,
            reasons: &mut reasons,
        };
        partition(body, &mut ctx)
    };
    let write_reasons = crate::analysis::gpu_write_proof::prove_write_disjointness(
        crate::analysis::gpu_write_proof::WriteProofRequest {
            body: &kernel,
            work_var: &index_var,
            bound: constant_n(&shape.count_expr, &info.consts),
            consts: &info.consts,
            state_arrays: &info.state_fields,
            precondition: Some(&contract.pre_condition),
        },
    );
    reasons.extend(write_reasons);
    shape.kernel_stmts = kernel;
    shape.host_stmts = host;
    if shape.kernel_stmts.is_empty() {
        reasons.push(format!(
            "accel '{}' has no offloadable statements (pure, disjoint, work-item-affine)",
            name
        ));
        shape.reasons = reasons;
        return shape;
    }

    // 3. Buffer contracts: array reads (shared) + array writes (disjoint) +
    //    read-only scalars. The counter `i` is the work-item id in the kernel
    //    (bound to get_global_id), never a device input — exclude it.
    let (reads, writes, mut scalars) = collect_buffers(&shape.kernel_stmts, info);
    scalars.retain(|s| s != &index_var);
    shape.read_buffers = reads;
    shape.write_buffers = writes;
    shape.scalar_ins = scalars;

    // 5. Flat types via the TypeUniverse.
    for buf in shape.read_buffers.iter().chain(shape.write_buffers.iter()) {
        if !info.array_is_flat(buf, universe) {
            reasons.push(format!(
                "accel '{}' array '{}' is not a flat scalar type (needs Int/UInt/Float/Bool/Char)",
                name, buf
            ));
        }
    }

    // 6. 2D dispatch geometry (plan 2026-08-31-gpu-next §2b): the body's own
    //    row/col decomposition names the width — `i >> k` says cols = 2^k,
    //    `i & (cols-1)` confirms it. Best-effort: no match stays 1D.
    shape.work_cols = detect_work_cols(&shape.kernel_stmts, &index_var);

    // 7. Dot-product reduction (plan 2026-09-01-cooperative-row-kernels):
    //    conservative structural match — the LAST statement is a foreach
    //    whose body is one mul-add into a local accumulator.
    shape.reduction = detect_reduction(&shape.kernel_stmts, &index_var);
    // 2026-11-06 (§12 W3/W3.1): Dot keeps priority; the idiom folds fill
    // the gap.
    if shape.reduction.is_none() {
        shape.reduction = detect_idiom_fold(&shape.kernel_stmts, &index_var);
    }
    // Dot: the OUT buffer is the shape's single write target.
    // 2026-11-06 (§12 W3/W3.1): the idiom fold's store target is the same
    // single write buffer — fill it for all kinds.
    if let Some(red) = shape.reduction.as_mut() {
        if matches!(
            red.kind,
            ReductionKind::Dot
                | ReductionKind::Sum
                | ReductionKind::Product
                | ReductionKind::Min
                | ReductionKind::Max
        ) {
            red.out_buf = shape.write_buffers.first().cloned().unwrap_or_default();
        }
    }
    // 8. Row softmax (M2a, plan 2026-09-17-abv-attention-ab): the three-pass
    //    form — Max# fold, Exp#-sum, normalize — over one row stride.
    //    Mutually exclusive with the dot reduction.
    if shape.reduction.is_none() {
        shape.reduction = detect_row_softmax(&shape.kernel_stmts, &index_var);
    }

    // 9. Deferred normalizer (M2, plan 2026-09-20-gpu-dialect-beyond-cuda):
    //    a division by a loop-completed scalar that can be deferred past the
    //    consumer's accumulation. Enables chain fusion (M3) by removing the
    //    normalization barrier.
    shape.deferred_normalize = detect_deferred_normalizer(&shape.kernel_stmts, &index_var);

    // 2026-11-06 (§12 W3): the Sum idiom lane decision, once (see the field
    // doc). Placed after every reduction detector so the kind is final.
    shape.idiom_lane = fold_idiom_lane(&shape, items);

    shape.eligible = reasons.is_empty();
    shape.reasons = reasons;
    shape
}

/// Recognize the three-phase row softmax (2026-09-17, M2a): a conservative
/// structural match over the kernel statements —
///   let m   = row[i * S + 0];
///   foreach c   { let v = row[..c..];  m = Max#(m, v); }
///   let s   = 0;
///   foreach c   { s = s + Exp#(row[..c..] - m); }
///   foreach c   { out[..c..] = Exp#(row[..c..] - m) / s; }
/// The cooperative lowering replaces the whole body: one 32-lane workgroup
/// per row, strided passes, warp reductions between phases. Constraints:
/// the row stride must fold to a literal-const (the same contract the dot
/// path enforces) AND be a multiple of 32 (in-bounds striding — no bounds
/// guards; attention KV strides are 256-aligned by construction).
/// Classify an init `let`: the first Index-read names the max local + row
/// buffer (`let m = row[i*S + 0]`), the first Decimal names the sum local
/// (`let s = 0`). Anything else is ignored (fail-closed via the pass
/// matchers).
fn note_init(
    name: &str,
    e: &Expr,
    max_local: &mut Option<String>,
    sum_local: &mut Option<String>,
    row_buf: &mut Option<String>,
) {
    if max_local.is_none() {
        if let Some(row) = row_init_buffer(e) {
            *max_local = Some(name.to_string());
            *row_buf = Some(row);
        }
    } else if sum_local.is_none() && matches!(e, Expr::Decimal(_)) {
        *sum_local = Some(name.to_string());
    }
}

/// The max-init read: `row[...]` — returns the row-buffer name.
fn row_init_buffer(e: &Expr) -> Option<String> {
    match e {
        Expr::Index(buf, _) => match buf.as_ref() {
            Expr::Identifier(n) => Some(n.clone()),
            _ => None,
        },
        _ => None,
    }
}

/// Record a range loop's end expression; returns its 1-based position
/// (None for non-ranges). The loop-item name is structural only — the
/// matchers key off the body, not the variable name — so it is not stored.
fn loop_index(list: &Expr, loops: &mut Vec<Expr>) -> Option<usize> {
    let Expr::Range { end, .. } = list else {
        return None;
    };
    loops.push(end.as_ref().clone());
    Some(loops.len())
}

/// Max pass: `let v = row[..c..]; m = Max#(m, v);`
fn match_max_pass(body: &[Statement]) -> bool {
    if body.len() != 2 {
        return false;
    }
    if !matches!(
        &body[0],
        Statement::Let {
            expr: Some(Expr::Index(_, _)),
            ..
        }
    ) {
        return false;
    }
    let Statement::Assign(_, rhs) = &body[1] else {
        return false;
    };
    matches!(rhs, Expr::Call(n, args, _) if n == "Max#" && args.len() == 2)
}

/// Exp-sum pass: `s = s + Exp#(row[..c..] - m);`
fn match_expsum_pass(body: &[Statement]) -> bool {
    if body.len() != 1 {
        return false;
    }
    let Statement::Assign(_, rhs) = &body[0] else {
        return false;
    };
    matches!(rhs, Expr::BinaryOp(crate::ast::BinaryOpKind::Add, _, _))
        && format!("{:?}", rhs).contains("\"Exp#\"")
}

/// Normalize pass: `out[..c..] = Exp#(row[..c..] - m) / s;` — returns the
/// out-buffer name.
fn match_normalize_pass(body: &[Statement]) -> Option<String> {
    if body.len() != 1 {
        return None;
    }
    let Statement::Assign(Expr::Index(buf, _), _) = &body[0] else {
        return None;
    };
    let out = match buf.as_ref() {
        Expr::Identifier(n) => n.clone(),
        _ => return None,
    };
    if !format!("{:?}", &body[0]).contains("\"Exp#\"") {
        return None;
    }
    Some(out)
}

fn detect_row_softmax(stmts: &[Statement], _index_var: &str) -> Option<ReductionInfo> {
    // Statement walk: [Let(m, ..), Foreach, Let(s, 0), Foreach, Foreach]
    let mut max_local: Option<String> = None;
    let mut sum_local: Option<String> = None;
    let mut row_buf: Option<String> = None;
    let mut out_buf: Option<String> = None;
    let mut loops: Vec<Expr> = Vec::new(); // loop END expressions, in order

    for stmt in stmts {
        match stmt {
            Statement::Let {
                name,
                expr: Some(e),
                ..
            } => {
                note_init(name, e, &mut max_local, &mut sum_local, &mut row_buf);
            }
            Statement::Foreach { list, body, .. } => {
                let pass = loop_index(list, &mut loops)?;
                let ok = match pass {
                    1 => match_max_pass(body),
                    2 => match_expsum_pass(body),
                    3 => {
                        out_buf = match_normalize_pass(body);
                        out_buf.is_some()
                    }
                    _ => false,
                };
                if !ok {
                    return None;
                }
            }
            _ => {}
        }
    }

    // Exactly three loops + both locals + both buffers; the three loops
    // share ONE end expression (folded to a literal + %32 gate at emission,
    // where consts are known).
    let _ = (max_local?, sum_local?);
    let row = row_buf?;
    let out = out_buf?;
    if loops.len() != 3 {
        return None;
    }
    let end0 = format!("{:?}", loops[0]);
    if format!("{:?}", loops[1]) != end0 || format!("{:?}", loops[2]) != end0 {
        return None;
    }
    Some(ReductionInfo {
        inner: loops[0].clone(),
        kind: ReductionKind::Softmax,
        row_buf: row,
        col_buf: String::new(),
        out_buf: out,
        // 2026-11-08: softmax/lane-order interaction is out of scope for the
        // seq-loop decision (documented follow-up); the declared-composite
        // gate governs the softmax lane.
        seq: false,
        foreach_approx: false,
        foreach_exact: false,
        foreach_parallel: false,
    })
}

/// True when `name` appears as an identifier anywhere in `e`.
fn expr_mentions(e: &Expr, name: &str) -> bool {
    match e {
        Expr::Identifier(n) => n == name,
        Expr::Index(a, i) => expr_mentions(a, name) || expr_mentions(i, name),
        Expr::BinaryOp(_, a, b) => expr_mentions(a, name) || expr_mentions(b, name),
        Expr::UnaryOp(_, a) => expr_mentions(a, name),
        Expr::Call(_, args, _) => args.iter().any(|a| expr_mentions(a, name)),
        Expr::MethodCall(recv, _, args, _) => {
            expr_mentions(recv, name) || args.iter().any(|a| expr_mentions(a, name))
        }
        Expr::Cast(a, _) | Expr::Deref(a) | Expr::AddrOf(a) | Expr::Consume(a) | Expr::Await(a) => {
            expr_mentions(a, name)
        }
        Expr::Range { start, end, .. } => expr_mentions(start, name) || expr_mentions(end, name),
        Expr::Slice {
            array,
            start,
            end,
            stride,
        } => {
            expr_mentions(array, name)
                || start.as_ref().is_some_and(|a| expr_mentions(a, name))
                || end.as_ref().is_some_and(|a| expr_mentions(a, name))
                || stride.as_ref().is_some_and(|a| expr_mentions(a, name))
        }
        Expr::Field(a, _) | Expr::Reflect(a, _, _) => expr_mentions(a, name),
        Expr::Tuple(xs) | Expr::List(xs) => xs.iter().any(|x| expr_mentions(x, name)),
        Expr::Within(a, b) => expr_mentions(a, name) || expr_mentions(b, name),
        _ => false,
    }
}

/// The top-level `dest = value` assigns of one statement list. Does NOT
/// descend into nested foreach bodies — every template keeps per-loop
/// effects at the loop's top level, and skipping nests only shrinks the
/// match (fail-closed).
fn top_assigns(stmts: &[Statement]) -> Vec<(&Expr, &Expr)> {
    stmts
        .iter()
        .filter_map(|s| match s {
            Statement::Assign(lhs, rhs) => Some((lhs, rhs)),
            _ => None,
        })
        .collect()
}

fn assigns_to(lhs: &Expr, name: &str) -> bool {
    matches!(lhs, Expr::Identifier(n) if n == name)
}

/// The self-additive merge form: `name = name + e` (either side). The
/// associativity/commutativity of `+` is what makes the deferral algebra
/// sound — a max-multiply or other merge does NOT qualify.
fn is_self_add(rhs: &Expr, name: &str) -> bool {
    let Expr::BinaryOp(crate::ast::BinaryOpKind::Add, a, b) = rhs else {
        return false;
    };
    matches!(a.as_ref(), Expr::Identifier(n) if n == name)
        || matches!(b.as_ref(), Expr::Identifier(n) if n == name)
}

/// One normalize body statement of the deferrable form:
/// `out[..v..] = <num> / den` with a numerator that never reads `den` (no
/// circularity). Returns `(out_buf, acc_elem)`; `acc_elem` is None when the
/// numerator is not a plain element read from a named buffer.
fn normalize_stmt_buffers(s: &Statement, den: &str) -> Option<(String, Option<String>)> {
    let Statement::Assign(lhs, rhs) = s else {
        return None;
    };
    if expr_mentions(lhs, den) {
        return None;
    }
    let Expr::Index(o, _) = lhs else {
        return None;
    };
    let Expr::Identifier(ob) = o.as_ref() else {
        return None;
    };
    let Expr::BinaryOp(crate::ast::BinaryOpKind::Div, num, divisor) = rhs else {
        return None;
    };
    let Expr::Identifier(dn) = divisor.as_ref() else {
        return None;
    };
    if dn != den || expr_mentions(num, den) {
        return None;
    }
    let acc = match num.as_ref() {
        Expr::Index(nb, _) => match nb.as_ref() {
            Expr::Identifier(nbn) => Some(nbn.clone()),
            _ => None,
        },
        _ => None,
    };
    Some((ob.clone(), acc))
}

/// Every body statement is `out[..v..] = <num> / den` with a numerator that
/// never reads `den` (no circularity). Returns `(out_buf, acc_buf)`;
/// `acc_buf` is non-empty only when EVERY numerator is a plain element read
/// from ONE buffer (the accumulator array form, e.g. attention's
/// `a_out[..d..] = acc[..d..] / l`).
fn normalize_body_buffers(body: &[Statement], den: &str) -> Option<(String, String)> {
    if body.is_empty() {
        return None;
    }
    let mut out_buf = String::new();
    let mut acc_buf = String::new();
    let mut all_acc_reads = true;
    for s in body {
        let (ob, acc) = normalize_stmt_buffers(s, den)?;
        if !out_buf.is_empty() && out_buf != ob {
            return None;
        }
        if out_buf.is_empty() {
            out_buf = ob;
        }
        match acc {
            Some(a) => {
                if !acc_buf.is_empty() && acc_buf != a {
                    return None;
                }
                acc_buf = a;
            }
            None => all_acc_reads = false,
        }
    }
    if !all_acc_reads {
        acc_buf.clear();
    }
    Some((out_buf, acc_buf))
}

/// Recognize the deferrable-normalize structure (M2, plan
/// 2026-09-20-gpu-dialect-beyond-cuda): a scalar accumulated by self-add in
/// exactly ONE foreach, and a trailing foreach whose body divides array
/// elements by it. The same structural class the PTX deferred-region
/// detector applies — lifted here so the decision is computed ONCE in the
/// frontend and consumed by the backend (frontend-driven dispatch; the
/// backend never re-derives it). No type or algorithm names are matched.
fn detect_deferred_normalizer(
    stmts: &[Statement],
    _index_var: &str,
) -> Option<DeferredNormalization> {
    // Candidate denominators: top-level zero-init scalar lets, each name
    // considered once.
    let mut seen: Vec<String> = Vec::new();
    for stmt in stmts {
        if let Statement::Let {
            name,
            expr: Some(e),
            ..
        } = stmt
        {
            if matches!(e, Expr::Decimal(0) | Expr::Float(0.0)) && !seen.contains(name) {
                seen.push(name.clone());
            }
        }
    }
    for den in seen {
        if let Some(info) = match_den(stmts, &den) {
            return Some(info);
        }
    }
    None
}

/// Prove one candidate denominator: single-writer (self-add in one loop
/// only), and a trailing normalize foreach whose body is pure division by
/// it. Anything else fails closed.
fn match_den(stmts: &[Statement], den: &str) -> Option<DeferredNormalization> {
    let (w, reduce_end) = single_self_add_loop(stmts, den)?;
    trailing_normalize_loop(stmts, den, w, reduce_end)
}

/// The single loop holding self-add writes to `den`, provided every write
/// to `den` is a self-add confined to that one loop and the init appears
/// exactly once. Any other write shape fails closed (None). Returns the
/// loop index and its range END (the reduction span).
fn single_self_add_loop(stmts: &[Statement], den: &str) -> Option<(usize, Expr)> {
    // The init must appear exactly once (re-init would break the
    // loop-completed proof).
    if stmts
        .iter()
        .filter(|s| matches!(s, Statement::Let { name, .. } if name == den))
        .count()
        != 1
    {
        return None;
    }
    let mut writer: Option<(usize, Expr)> = None;
    for (idx, stmt) in stmts.iter().enumerate() {
        let Statement::Foreach { list, body, .. } = stmt else {
            continue;
        };
        let mut hit = false;
        for (lhs, rhs) in top_assigns(body) {
            if !assigns_to(lhs, den) {
                continue;
            }
            if !is_self_add(rhs, den) {
                return None;
            }
            hit = true;
        }
        if !hit {
            continue;
        }
        if writer.as_ref().is_some_and(|(i, _)| *i != idx) {
            return None;
        }
        let Expr::Range { end, .. } = list.as_ref() else {
            return None;
        };
        writer = Some((idx, end.as_ref().clone()));
    }
    let w = writer?;
    // No top-level scalar write outside loops.
    for (lhs, _) in top_assigns(stmts) {
        if assigns_to(lhs, den) {
            return None;
        }
    }
    Some(w)
}

/// The first foreach AFTER `after` whose body is pure division by `den`.
/// Earlier non-matching loops (e.g. an intermediate fill pass) are skipped,
/// not fatal.
fn trailing_normalize_loop(
    stmts: &[Statement],
    den: &str,
    after: usize,
    reduce_end: Expr,
) -> Option<DeferredNormalization> {
    for (idx, stmt) in stmts.iter().enumerate().skip(after + 1) {
        let Statement::Foreach {
            item, list, body, ..
        } = stmt
        else {
            continue;
        };
        let Expr::Range { end, .. } = list.as_ref() else {
            continue;
        };
        let Some((out_buf, acc_buf)) = normalize_body_buffers(body, den) else {
            continue;
        };
        return Some(DeferredNormalization {
            denominator: den.to_string(),
            acc_buf,
            out_buf,
            normalize_var: item.clone(),
            normalize_end: end.as_ref().clone(),
            reduce_end,
        });
    }
    None
}

/// Recognize a dot-product reduction: a foreach whose body is exactly one
/// assignment `acc = acc + f1[..k..] * f2[..k..]` (either mul order) with
/// the accumulator self-referencing on one additive side. Returns the loop
/// END expression for the cooperative lowering.
fn detect_reduction(stmts: &[Statement], index_var: &str) -> Option<ReductionInfo> {
    use crate::ast::BinaryOpKind::{Add, Mul};
    for stmt in stmts {
        let Statement::Foreach {
            list,
            body,
            modifiers,
            ..
        } = stmt
        else {
            continue;
        };
        let seq = modifiers.iter().any(|m| m.name == "seq");
        let foreach_approx = modifiers.iter().any(|m| m.name == "approx");
        let foreach_exact = modifiers.iter().any(|m| m.name == "exact");
        let foreach_parallel = modifiers.iter().any(|m| m.name == "parallel");
        let Expr::Range { end, .. } = list.as_ref() else {
            continue;
        };
        if body.len() != 1 {
            continue;
        }
        let Statement::Assign(lhs, rhs) = &body[0] else {
            continue;
        };
        let Expr::Identifier(acc) = lhs else {
            continue;
        };
        let rhs_ref: &Expr = rhs;
        let Expr::BinaryOp(Add, a, b) = rhs_ref else {
            continue;
        };
        let is_self = |e: &Expr| matches!(e, Expr::Identifier(n) if n == acc);
        let is_mul = |e: &Expr| matches!(e, Expr::BinaryOp(Mul, _, _));
        let (ar, br): (&Expr, &Expr) = (a, b);
        if !((is_self(ar) && is_mul(br)) || (is_mul(ar) && is_self(br))) {
            continue;
        }
        // Both mul operands must reference the loop var — they index with it.
        // The loop item name check is structural (the mul sides contain
        // Index expressions); a full var-flow proof is the lowerer's job.
        // 2026-09-17 (M2a): name the dot's buffers for the cooperative PTX
        // lowering — the mul operand whose index references the node's index
        // var is the ROW buffer (`a[i*K + k]`), the other is the COL buffer
        // (`x[k]`). The out buffer is the shape's single write target (the
        // caller fills it — write_buffers is computed before this runs).
        let mut row = String::new();
        let mut col = String::new();
        let mul = if is_mul(ar) { ar } else { br };
        if let Expr::BinaryOp(Mul, l, r) = mul {
            // 2026-09-17: proper identifier containment — a substring check
            // on the Debug dump matches the word "Identifier" itself.
            let has_iv = |e: &Expr| -> bool {
                let mut found = false;
                fn walk(e: &Expr, name: &str, found: &mut bool) {
                    match e {
                        Expr::Identifier(n) => {
                            if n == name {
                                *found = true;
                            }
                        }
                        Expr::BinaryOp(_, l, r) => {
                            walk(l, name, found);
                            walk(r, name, found);
                        }
                        Expr::Index(_, i) => walk(i, name, found),
                        _ => {}
                    }
                }
                walk(e, index_var, &mut found);
                found
            };
            for f in [l.as_ref(), r.as_ref()] {
                if let Expr::Index(buf, i) = f {
                    if let Expr::Identifier(name) = buf.as_ref() {
                        if has_iv(i) {
                            row = name.clone();
                        } else {
                            col = name.clone();
                        }
                    }
                }
            }
        }
        return Some(ReductionInfo {
            inner: end.as_ref().clone(),
            kind: ReductionKind::Dot,
            row_buf: row,
            col_buf: col,
            out_buf: String::new(),
            seq,
            foreach_approx,
            foreach_exact,
            foreach_parallel,
        });
    }
    None
}

/// 2026-11-06 (§12 idiom lane, W3): the hand-written SUM fold —
/// `acc = acc + buf[k]` (or commuted) in a single-statement foreach over a
/// range. Structural facts only: single accumulator, one additive fold
/// statement, operand a single buffer Index whose index does not reference
/// the accumulator (gate 1: structure, not name). The Dot detector above
/// keeps priority — a mul-add fold is still Dot. Near-misses (multi-
/// statement bodies, accumulator read inside the operand, non-Index
/// operands) fall to the general lowering; W4 gives them named why-nots.
enum FoldClass {
    NotFold,
    Fold(ReductionInfo),
    NearMiss(&'static str),
}

/// True when `e` mentions identifier `name` anywhere.
fn expr_reads(e: &Expr, name: &str) -> bool {
    match e {
        Expr::Identifier(n) => n == name,
        Expr::BinaryOp(_, l, r) => expr_reads(l, name) || expr_reads(r, name),
        Expr::Index(b, i) => expr_reads(b, name) || expr_reads(i, name),
        Expr::Call(_, args, _) => args.iter().any(|a| expr_reads(a, name)),
        _ => false,
    }
}

/// Classify the shape: a recognized fold, a fold-shaped near-miss (W4 names
/// the reason), or not fold-shaped at all.
fn classify_idiom_fold(stmts: &[Statement]) -> FoldClass {
    use crate::ast::BinaryOpKind::{Add, Mul};
    for stmt in stmts {
        let Statement::Foreach {
            list,
            body,
            modifiers,
            ..
        } = stmt
        else {
            continue;
        };
        let seq = modifiers.iter().any(|m| m.name == "seq");
        let foreach_approx = modifiers.iter().any(|m| m.name == "approx");
        let foreach_exact = modifiers.iter().any(|m| m.name == "exact");
        let foreach_parallel = modifiers.iter().any(|m| m.name == "parallel");
        let Expr::Range { end, .. } = list.as_ref() else {
            continue;
        };
        // The accumulator assignment is the first statement writing an
        // identifier whose right-hand side reads that same identifier.
        let Some((acc, rhs)) = body.iter().find_map(|st| match st {
            Statement::Assign(lhs, rhs) => match lhs {
                Expr::Identifier(n) if expr_reads(rhs, n) => Some((n.clone(), rhs)),
                _ => None,
            },
            _ => None,
        }) else {
            continue;
        };
        if body.len() != 1 {
            return FoldClass::NearMiss(
                "the fold body must be a single statement (initialize the accumulator before the loop)",
            );
        }
        // Accepted fold forms (W3/W3.1): `acc = acc ⊕ x` with ⊕ ∈ {+, *},
        // and `acc = Min#/Max#(acc, x)` — commuted forms included.
        let parsed: Option<(ReductionKind, &Expr, &Expr)> = match rhs {
            Expr::BinaryOp(Add, a, b) => Some((ReductionKind::Sum, a, b)),
            Expr::BinaryOp(Mul, a, b) => Some((ReductionKind::Product, a, b)),
            Expr::Call(name, args, _) if args.len() == 2 => match name.as_str() {
                "Max#" => Some((ReductionKind::Max, &args[0], &args[1])),
                "Min#" => Some((ReductionKind::Min, &args[0], &args[1])),
                _ => None,
            },
            _ => None,
        };
        let Some((kind, lhs_e, rhs_e)) = parsed else {
            return FoldClass::NearMiss(
                "only `+`, `*`, `Min#` and `Max#` folds are recognized (this operator is not associative for the lane)",
            );
        };
        let is_self = |e: &Expr| matches!(e, Expr::Identifier(n) if *n == acc);
        let (_acc_side, operand): (&Expr, &Expr) = if is_self(lhs_e) && !is_self(rhs_e) {
            (lhs_e, rhs_e)
        } else if is_self(rhs_e) && !is_self(lhs_e) {
            (rhs_e, lhs_e)
        } else {
            continue;
        };
        let Expr::Index(buf, idx) = operand else {
            return FoldClass::NearMiss(
                "the folded operand must be a plain buffer read, e.g. `a[i * K + k]`",
            );
        };
        let Expr::Identifier(buf_name) = buf.as_ref() else {
            continue;
        };
        if expr_reads(idx, &acc) {
            return FoldClass::NearMiss(
                "the folded index reads the accumulator — that is a scan, not a fold",
            );
        }
        return FoldClass::Fold(ReductionInfo {
            inner: end.as_ref().clone(),
            kind,
            row_buf: buf_name.clone(),
            col_buf: String::new(),
            out_buf: String::new(),
            seq,
            foreach_approx,
            foreach_exact,
            foreach_parallel,
        });
    }
    FoldClass::NotFold
}

fn detect_idiom_fold(stmts: &[Statement], _index_var: &str) -> Option<ReductionInfo> {
    match classify_idiom_fold(stmts) {
        FoldClass::Fold(r) => Some(r),
        _ => None,
    }
}

/// W4 (2026-11-08): why a fold-shaped foreach did not become an idiom fold.
/// `None` when the shape is not fold-shaped at all (no near-miss claim).
pub fn diagnose_idiom_fold(stmts: &[Statement]) -> Option<&'static str> {
    match classify_idiom_fold(stmts) {
        FoldClass::NearMiss(reason) => Some(reason),
        _ => None,
    }
}

/// §12 lane gate (W3): the Sum idiom routes into the reduction synthesis
/// when the structure holds AND the geometry is warp-shaped (literal const
/// length, divisible by the 32-lane subgroup — each subgroup reduces one
/// row) AND the numeric license holds (Int: wrapping add is exactly
/// associative). Float folds fail gate 3 here and stay on the general
/// lowering — the lane sites surface the why-not.
pub fn is_fold_idiom_shape(shape: &KernelShape) -> bool {
    matches!(
        shape.reduction.as_ref().map(|r| &r.kind),
        Some(ReductionKind::Sum | ReductionKind::Product | ReductionKind::Min | ReductionKind::Max)
    ) && !kernel_stmts_decompose_counter(shape)
}

/// Gate-3 numeric license for the Sum lane: the folded buffer's element
/// type is the Int fundamental (wrapping `add i64` — exact under
/// reassociation). False for Float/other until a numeric contract exists.
pub fn fold_buffer_is_int(items: &[TopLevel], buf: &str) -> bool {
    for f in crate::backend::spirv::lower::collect_state_fields(items) {
        if f.name != buf {
            continue;
        }
        return match &f.ty {
            crate::ast::Type::Vector(inner, _) => **inner == crate::ast::Type::int(),
            ty => ty == &crate::ast::Type::int(),
        };
    }
    false
}

/// 2026-11-08 (observability razor, `seq` contract): a `seq` declaration
/// whose removal preserves observable order is redundant. Advisory only —
/// the constraint is still honored when it fires.
///
/// Provable cases (conservative):
/// - an INTEGER fold: wrapping add/mul and min/max are order-independent, so
///   iteration order is not observable;
/// - an eligible effect-free, disjoint map (`shape.eligible` — the accel
///   proof's flat-disjoint body): no cross-iteration effects, so order is
///   not observable.
/// Float folds never warn: rounding makes the accumulation order observable.
pub fn seq_redundancy(shape: &KernelShape, items: &[TopLevel]) -> Option<&'static str> {
    let has_seq = shape.kernel_stmts.iter().any(|st| {
        matches!(
            st,
            Statement::Foreach { modifiers, .. }
                if modifiers.iter().any(|m| m.name == "seq")
        )
    });
    if !has_seq {
        return None;
    }
    if let Some(red) = &shape.reduction {
        let is_fold = matches!(
            red.kind,
            ReductionKind::Sum | ReductionKind::Product | ReductionKind::Min | ReductionKind::Max
        );
        if is_fold && fold_buffer_is_int(items, &red.row_buf) {
            return Some("`seq` is redundant here: integer folds are order-independent");
        }
        return None;
    }
    if shape.eligible {
        return Some(
            "`seq` has no observable effect here: the loop is an independent, effect-free map ",
        );
    }
    None
}

/// Why the §12 Sum idiom lane did not fire (W4: named facts, not a
/// catch-all message). One variant per blocked gate, in the order the
/// author should inspect them: structure, geometry, then the numeric
/// license.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FoldIdiomBlock {
    /// No Sum fold was detected in the shape at all.
    NoFold,
    /// The fold's `foreach` declared `seq` — the iteration order is part of
    /// the observable semantics, so the float fold is not reassociated.
    /// (Integer folds are order-independent; `seq` is redundant there.)
    SeqPinned,
    /// The node declared `exact` — precise sequential evaluation is
    /// required, so the float fold is not reassociated. (Int folds are
    /// unaffected: their reassociation is exact.)
    ExactPinned,
    /// The body decomposes the counter (`i / N`, `i % N`), so the row form
    /// cannot bind (one row per subgroup needs an affine row stride).
    CounterDecomposed,
    /// The fold length is not a resolvable literal const.
    LengthNotConst,
    /// The fold length is not a positive multiple of the 32-lane subgroup.
    LengthNotMultiple32,
    /// Gate 3: only Int (wrapping add) is exactly associative; Float
    /// reassociation changes rounding versus the CPU lane and needs a
    /// numeric contract before it can be licensed.
    FloatUnlicensed,
}

impl FoldIdiomBlock {
    /// Author-facing why-not text (house diagnostic style: what failed and
    /// the concrete fix).
    pub fn describe(self) -> &'static str {
        match self {
            FoldIdiomBlock::NoFold => "no single-accumulator fold was recognized",
            FoldIdiomBlock::SeqPinned => {
                "the fold's foreach declares `seq` — iteration order is observable (float \
                 accumulation order pinned); remove `seq` and declare `approx` to license the \
                 parallel lane"
            }
            FoldIdiomBlock::ExactPinned => {
                "the node declares `exact` — sequential evaluation is pinned, so the float fold is \
                 not reassociated (remove `exact` and declare `approx` to license the parallel lane)"
            }
            FoldIdiomBlock::CounterDecomposed => {
                "the body decomposes the counter (i / N or i % N); the row form needs an affine row stride"
            }
            FoldIdiomBlock::LengthNotConst => "the fold length is not a literal const",
            FoldIdiomBlock::LengthNotMultiple32 => {
                "the fold length is not a positive multiple of 32 (one subgroup reduces one row)"
            }
            FoldIdiomBlock::FloatUnlicensed => {
                "float fold reassociation needs the node's `approx` declaration (accepts last-bit \
                 rounding differences), or `exact` to pin the sequential order; Int folds are exact \
                 without either"
            }
        }
    }
}

/// The §12 W3 lane decision with the blocked gate named (W4). `Ok(())` =
/// the lane fires; `Err(block)` = why it does not.
pub fn fold_idiom_outcome(shape: &KernelShape, items: &[TopLevel]) -> Result<(), FoldIdiomBlock> {
    let Some(red) = &shape.reduction else {
        return Err(FoldIdiomBlock::NoFold);
    };
    if !matches!(
        red.kind,
        ReductionKind::Sum | ReductionKind::Product | ReductionKind::Min | ReductionKind::Max
    ) {
        return Err(FoldIdiomBlock::NoFold);
    }
    if kernel_stmts_decompose_counter(shape) {
        return Err(FoldIdiomBlock::CounterDecomposed);
    }
    let consts = crate::analysis::gemm_shape::folded_const_map(items);
    let Some(k) = crate::analysis::gemm_shape::lit(&red.inner, &consts) else {
        return Err(FoldIdiomBlock::LengthNotConst);
    };
    if k <= 0 || k % 32 != 0 {
        return Err(FoldIdiomBlock::LengthNotMultiple32);
    }
    let is_float = !fold_buffer_is_int(items, &red.row_buf);
    if is_float {
        check_float_fold_license(shape, red)?;
    }
    Ok(())
}

/// Numeric licence gate for a float fold (SPEC §2.4, §11.4).
fn check_float_fold_license(
    shape: &KernelShape,
    red: &ReductionInfo,
) -> Result<(), FoldIdiomBlock> {
    // 2026-11-08 precedence (strongest pin first): `seq` (order observable) >
    // per-fold `exact` > per-fold `approx` > node `exact` > node `approx` >
    // precise default. 2026-12-17 (parallel-foreach): `parallel` implies
    // `approx` and suppresses the `seq` pin; a contradiction with `seq`/`exact`
    // is already rejected by the parser.
    if red.seq && !red.foreach_parallel {
        return Err(FoldIdiomBlock::SeqPinned);
    }
    if red.foreach_exact && !red.foreach_parallel {
        return Err(FoldIdiomBlock::ExactPinned);
    }
    let node_licensed = shape.approx_declared && !shape.exact_declared;
    if red.foreach_approx || red.foreach_parallel || node_licensed {
        return Ok(());
    }
    Err(if shape.exact_declared {
        FoldIdiomBlock::ExactPinned
    } else {
        FoldIdiomBlock::FloatUnlicensed
    })
}

/// The full W3/W3.1 lane predicate: structure + geometry + numeric license.
pub fn fold_idiom_lane(shape: &KernelShape, items: &[TopLevel]) -> bool {
    fold_idiom_outcome(shape, items).is_ok()
}

/// Derive the 2D dispatch width from the kernel body's shift/mask uses of
/// the work-item id. Returns Some(cols) when a shift `i >> k` (k in 1..=31)
/// appears and every mask `i & m` agrees with cols = 2^k (m == cols - 1).
fn detect_work_cols(stmts: &[Statement], index_var: &str) -> Option<u64> {
    let mut shift_cols: Option<u64> = None;
    let mut mask_cols: Option<u64> = None;
    for stmt in stmts {
        scan_stmt_work_cols(stmt, index_var, &mut shift_cols, &mut mask_cols);
    }
    match (shift_cols, mask_cols) {
        (Some(c), Some(m)) if c == m => Some(c),
        (Some(c), None) => Some(c),
        _ => None,
    }
}

fn scan_expr_work_cols(
    e: &Expr,
    index_var: &str,
    shift_cols: &mut Option<u64>,
    mask_cols: &mut Option<u64>,
) {
    if let Some(cols) = shift_of_index(e, index_var) {
        if shift_cols.is_none() {
            *shift_cols = Some(cols);
        }
        return;
    }
    if let Some(cols) = mask_of_index(e, index_var) {
        update_mask_evidence(mask_cols, cols);
        return;
    }
    for child in child_exprs(e) {
        scan_expr_work_cols(child, index_var, shift_cols, mask_cols);
    }
}

/// `i >> k` with k in 1..=31 names cols = 2^k.
fn shift_of_index(e: &Expr, index_var: &str) -> Option<u64> {
    let Expr::BinaryOp(BinaryOpKind::Shr, l, r) = e else {
        return None;
    };
    if !matches!(l.as_ref(), Expr::Identifier(v) if v == index_var) {
        return None;
    }
    let Expr::Decimal(k) = r.as_ref() else {
        return None;
    };
    if *k < 1 || *k > 31 {
        return None;
    }
    Some(1u64 << *k)
}

/// `i & m` with m+1 a power of two names cols = m+1.
fn mask_of_index(e: &Expr, index_var: &str) -> Option<u64> {
    let Expr::BinaryOp(BinaryOpKind::BitAnd, l, r) = e else {
        return None;
    };
    if !matches!(l.as_ref(), Expr::Identifier(v) if v == index_var) {
        return None;
    }
    let Expr::Decimal(m) = r.as_ref() else {
        return None;
    };
    if *m <= 0 || (*m as u64).next_power_of_two() != *m as u64 {
        return None;
    }
    Some(*m as u64 + 1)
}

fn update_mask_evidence(mask_cols: &mut Option<u64>, cols: u64) {
    match mask_cols {
        None => *mask_cols = Some(cols),
        Some(existing) if *existing != cols => {
            // conflicting masks: poison the mask evidence
            *mask_cols = Some(u64::MAX);
        }
        _ => {}
    }
}

fn scan_stmt_work_cols(
    stmt: &Statement,
    index_var: &str,
    shift_cols: &mut Option<u64>,
    mask_cols: &mut Option<u64>,
) {
    match stmt {
        Statement::Assign(lhs, rhs) => {
            scan_expr_work_cols(lhs, index_var, shift_cols, mask_cols);
            scan_expr_work_cols(rhs, index_var, shift_cols, mask_cols);
        }
        Statement::Foreach { list, body, .. } => {
            scan_expr_work_cols(list, index_var, shift_cols, mask_cols);
            for s in body {
                scan_stmt_work_cols(s, index_var, shift_cols, mask_cols);
            }
        }
        _ => {}
    }
}

/// Direct expression children (best-effort walk for the 2D scan).
fn child_exprs(e: &Expr) -> Vec<&Expr> {
    match e {
        Expr::BinaryOp(_, l, r) => vec![l.as_ref(), r.as_ref()],
        Expr::UnaryOp(_, a) => vec![a.as_ref()],
        Expr::Index(o, i) => vec![o.as_ref(), i.as_ref()],
        Expr::Call(_, args, _) => args.iter().collect(),
        Expr::MethodCall(recv, _, args, _) => {
            let mut v: Vec<&Expr> = vec![recv.as_ref()];
            v.extend(args.iter());
            v
        }
        _ => Vec::new(),
    }
}

/// Walk kernel statements collecting the buffer contract:
/// array reads → read_buffers, array writes → write_buffers, scalar state/const
/// reads → scalar_ins (read-only inputs). Returns sorted lists.
fn collect_buffers(
    stmts: &[Statement],
    info: &ProgramInfo,
) -> (Vec<String>, Vec<String>, Vec<String>) {
    let mut reads: HashSet<String> = HashSet::new();
    let mut writes: HashSet<String> = HashSet::new();
    let mut scalars: HashSet<String> = HashSet::new();
    for stmt in stmts {
        collect_stmt_buffers(stmt, info, &mut reads, &mut writes, &mut scalars);
    }
    let mut reads: Vec<String> = reads.into_iter().collect();
    let mut writes: Vec<String> = writes.into_iter().collect();
    let mut scalars: Vec<String> = scalars.into_iter().collect();
    reads.sort();
    writes.sort();
    scalars.sort();
    (reads, writes, scalars)
}

fn collect_stmt_buffers(
    stmt: &Statement,
    info: &ProgramInfo,
    reads: &mut HashSet<String>,
    writes: &mut HashSet<String>,
    scalars: &mut HashSet<String>,
) {
    match stmt {
        Statement::Let { expr, .. } => {
            if let Some(e) = expr {
                collect_expr_buffers(e, info, reads, writes, scalars);
            }
        }
        Statement::Assign(lhs, rhs) => {
            collect_expr_buffers(rhs, info, reads, writes, scalars);
            if let Expr::Index(arr, _) = lhs {
                if let Expr::Identifier(n) = arr.as_ref() {
                    writes.insert(n.clone());
                }
            }
        }
        Statement::Guarded(cond, body) => {
            collect_expr_buffers(cond, info, reads, writes, scalars);
            for s in body {
                collect_stmt_buffers(s, info, reads, writes, scalars);
            }
        }
        Statement::Block(b) => {
            for s in b {
                collect_stmt_buffers(s, info, reads, writes, scalars);
            }
        }
        // 2026-09-01 (Track B find): Foreach bodies were INVISIBLE to the
        // buffer walk — every cooperative kernel's read/write_buffers were
        // empty (the eligibility flatness checks were vacuous). The foreach
        // list (a range — no state access) and body are walked like Guarded.
        Statement::Foreach { list, body, .. } => {
            collect_expr_buffers(list, info, reads, writes, scalars);
            for s in body {
                collect_stmt_buffers(s, info, reads, writes, scalars);
            }
        }
        _ => {}
    }
}

fn collect_expr_buffers(
    expr: &Expr,
    info: &ProgramInfo,
    reads: &mut HashSet<String>,
    writes: &mut HashSet<String>,
    scalars: &mut HashSet<String>,
) {
    match expr {
        Expr::Identifier(name)
            if info.state_fields.contains(name) || info.consts.contains_key(name) =>
        {
            scalars.insert(name.clone());
        }
        Expr::Index(arr, idx) => {
            collect_expr_buffers(arr, info, reads, writes, scalars);
            collect_expr_buffers(idx, info, reads, writes, scalars);
            if let Expr::Identifier(n) = arr.as_ref() {
                reads.insert(n.clone());
            }
        }
        Expr::BinaryOp(_, l, r) => {
            collect_expr_buffers(l, info, reads, writes, scalars);
            collect_expr_buffers(r, info, reads, writes, scalars);
        }
        Expr::Call(name, call_args, _) => {
            // 2026-10-01 (plan `2026-10-01-atomic-element-rmw.md`): the
            // element-addressed atomic family — args[0] is a whole-array
            // RMW target: read AND write. The atomic call IS the explicit
            // Rule-22 classification (concurrent shared write, race-free
            // at the instruction level); the disjoint-write proof does
            // not see it — it inspects `Assign` statements, and an atomic
            // target is deliberately exempt from affine-index disjointness.
            if name.starts_with("Atomic") && name.ends_with("At#") {
                if let Some(Expr::Identifier(n)) = call_args.first() {
                    reads.insert(n.clone());
                    writes.insert(n.clone());
                }
                for a in call_args.iter().skip(1) {
                    collect_expr_buffers(a, info, reads, writes, scalars);
                }
                return;
            }
            for a in call_args {
                collect_expr_buffers(a, info, reads, writes, scalars);
            }
        }
        Expr::UnaryOp(_, e) => collect_expr_buffers(e, info, reads, writes, scalars),
        Expr::Cast(e, _) => collect_expr_buffers(e, info, reads, writes, scalars),
        Expr::If(..) => collect_if_expr_buffers(expr, info, reads, writes, scalars),
        Expr::Match(scrutinee, arms) => {
            collect_expr_buffers(scrutinee, info, reads, writes, scalars);
            for arm in arms {
                collect_match_arm_buffers(
                    arm.guard.as_ref(),
                    &arm.body,
                    info,
                    reads,
                    writes,
                    scalars,
                );
            }
        }
        Expr::Tuple(items) | Expr::List(items) => {
            for i in items {
                collect_expr_buffers(i, info, reads, writes, scalars);
            }
        }
        _ => {}
    }
}

fn collect_if_expr_buffers(
    expr: &Expr,
    info: &ProgramInfo,
    reads: &mut HashSet<String>,
    writes: &mut HashSet<String>,
    scalars: &mut HashSet<String>,
) {
    if let Expr::If(condition, then_expr, else_expr) = expr {
        collect_expr_buffers(condition, info, reads, writes, scalars);
        collect_expr_buffers(then_expr, info, reads, writes, scalars);
        if let Some(else_expr) = else_expr.as_deref() {
            collect_expr_buffers(else_expr, info, reads, writes, scalars);
        }
    }
}

fn collect_match_arm_buffers(
    guard: Option<&Expr>,
    body: &Expr,
    info: &ProgramInfo,
    reads: &mut HashSet<String>,
    writes: &mut HashSet<String>,
    scalars: &mut HashSet<String>,
) {
    if let Some(guard) = guard {
        collect_expr_buffers(guard, info, reads, writes, scalars);
    }
    collect_expr_buffers(body, info, reads, writes, scalars);
}

fn expr_writes_local(expr: &Expr, locals: &HashSet<String>) -> bool {
    matches!(expr, Expr::Identifier(name) if locals.contains(name))
}

fn stmt_writes_local(stmt: &Statement, locals: &HashSet<String>) -> bool {
    match stmt {
        Statement::Assign(lhs, _) => expr_writes_local(lhs, locals),
        Statement::Guarded(_, body) | Statement::Block(body) => {
            body.iter().any(|s| stmt_writes_local(s, locals))
        }
        Statement::Foreach { item, body, .. } => {
            let mut nested = locals.clone();
            nested.remove(item);
            body.iter().any(|s| stmt_writes_local(s, &nested))
        }
        _ => false,
    }
}

fn body_writes_local(body: &[Statement], locals: &HashSet<String>) -> bool {
    body.iter().any(|s| stmt_writes_local(s, locals))
}

/// Resolve the work-item count to a compile-time constant when possible.
/// `const N = 100;` and literals are static; `get_env_int!` etc. are runtime.
fn constant_n(count_expr: &Option<Expr>, consts: &HashMap<String, Expr>) -> Option<u64> {
    match count_expr {
        Some(Expr::Decimal(n)) if *n > 0 => Some(*n as u64),
        Some(Expr::Identifier(name)) => match consts.get(name) {
            Some(Expr::Decimal(n)) if *n > 0 => Some(*n as u64),
            _ => None,
        },
        _ => None,
    }
}

/// The per-body decision: force skips the speedup gate; try mode verifies
/// statically (known N) or defers to the runtime probe (runtime N).
fn decide(shape: &KernelShape, forced: bool, info: &ProgramInfo) -> AccelDecision {
    if !shape.eligible {
        return AccelDecision::Cpu;
    }
    if forced {
        return AccelDecision::Gpu;
    }
    match constant_n(&shape.count_expr, &info.consts) {
        Some(n) => {
            // Reuse the arithmetic-intensity cost model for the crossover.
            let est = crate::analysis::gpu_cost::estimate(&shape.kernel_stmts, n);
            if n >= est.crossover_point {
                AccelDecision::Gpu
            } else {
                AccelDecision::Cpu
            }
        }
        None => AccelDecision::Probe,
    }
}

/// Analyze every candidate body. Requires a populated TypeUniverse for the
/// flat-type proof; without one, no accel decisions are produced (the LLVM
/// backend always supplies it).
pub fn analyze(
    items: &[TopLevel],
    universe: Option<&TypeUniverse>,
    // 2026-11-08 (attr plan): the offload policy is a COMPILER MODE
    // (`--accel`); source metadata no longer carries it.
    mode_override: Option<AccelMode>,
) -> HashMap<String, AccelEntry> {
    let mut out = HashMap::new();
    let Some(universe) = universe else {
        return out;
    };
    let mode = mode_override.unwrap_or(AccelMode::TryKeyword);
    let info = ProgramInfo::build(items);
    for item in items {
        let txn = match item {
            TopLevel::Transaction(t) => t,
            _ => continue,
        };
        let marked = txn.modifiers.iter().any(|m| m.name == "accel");
        if !(mode.targets_all() || (mode.targets_marked() && marked)) {
            continue;
        }
        let forced = mode.forces_marked() && marked;
        let approx_declared = txn.modifiers.iter().any(|m| m.name == "approx");
        let exact_declared = txn.modifiers.iter().any(|m| m.name == "exact");
        let shape = prove_kernel(
            &txn.name,
            &txn.body,
            &txn.contract,
            &info,
            universe,
            items,
            approx_declared,
            exact_declared,
        );
        let decision = decide(&shape, forced, &info);
        // 2026-11-09: opt-in explain for lane debugging (never silent about
        // why an authored `accel` body does not reach the device).
        if std::env::var_os("BRIEV_ACCEL_EXPLAIN").is_some() {
            let reasons = if shape.reasons.is_empty() {
                "-".to_string()
            } else {
                shape.reasons.join("; ")
            };
            eprintln!(
                "[accel] {}: eligible={} decision={:?} reasons={}",
                txn.name, shape.eligible, decision, reasons
            );
        }
        out.insert(
            txn.name.clone(),
            AccelEntry {
                mode,
                forced,
                shape,
                decision,
            },
        );
    }
    out
}

/// Bodies the source marks `accel` that will NOT run on the device in this
/// compilation, as ready-to-print what/why/fix messages (sorted by body name).
///
/// 2026-11-17 (survey finding): the eligibility gate only ever spoke through a
/// codegen warning on the *emission* path, so a marked body the analyser
/// declined was compiled for the CPU in silence — `benchmarks/recommender.bv`
/// declares three `async accel node`s and emitted zero kernels with no
/// diagnostic, and six of the Intel G0 gate fixtures did the same under the
/// default mode (their gate hid it by passing `--accel=force`). A declaration
/// of device execution must never be dropped quietly: either the kernel is
/// emitted, or the author is told why it was not.
///
/// A caller turns these into warnings, or into a hard error under
/// `--deny-accel-cpu-fallback` (the same warn-by-default / deny-in-CI shape as
/// `--deny-memory-ambiguity`).
pub fn undelivered_device_bodies(
    items: &[TopLevel],
    accel: &HashMap<String, AccelEntry>,
) -> Vec<String> {
    let mut out = Vec::new();
    for item in items {
        let txn = match item {
            TopLevel::Transaction(t) => t,
            _ => continue,
        };
        if !txn.modifiers.iter().any(|m| m.name == "accel") {
            continue;
        }
        // Absent from the map, or present with a CPU decision: either way the
        // kernel never reached the device.
        let entry = accel.get(&txn.name);
        let decided_gpu = matches!(
            entry.map(|e| &e.decision),
            Some(AccelDecision::Gpu) | Some(AccelDecision::Probe)
        );
        if decided_gpu {
            continue;
        }
        let reasons = entry.map(|e| e.shape.reasons.clone()).unwrap_or_default();
        let why = if !reasons.is_empty() {
            reasons.join("; ")
        } else if entry.map(|e| e.shape.eligible).unwrap_or(false) {
            // Eligible but not chosen: try mode could not prove a device win
            // for this shape. The kernel is emittable — the default policy
            // simply declines to dispatch it.
            "the kernel shape is valid, but this mode could not prove a device win for it (try-mode miss)".to_string()
        } else {
            "no kernel shape was derived for this body".to_string()
        };
        out.push(format!(
            "accel node '{}' will run on the CPU lane, not the device\n  why:  {}\n  fix:  restructure the body to the kernel surface (let / assign / expression / term over integer expressions), or pass `--accel=force` to dispatch it anyway; every timing for this node is a CPU number",
            txn.name, why
        ));
    }
    out.sort();
    out
}

/// Canonical, deterministic rendering of one entry. The parity harness
/// compares this string between the AST and HIR analyses; BTreeMap key order
/// keeps the map side deterministic.
pub(crate) fn canonical_entry(entry: &AccelEntry) -> String {
    format!("{entry:#?}")
}

/// Deterministic whole-map canonicalisation for the HIR consumer oracle.
pub(crate) fn canonical_entries(
    entries: &HashMap<String, AccelEntry>,
) -> std::collections::BTreeMap<String, String> {
    entries
        .iter()
        .map(|(name, entry)| (name.clone(), canonical_entry(entry)))
        .collect()
}

/// Test-only AST dump: analyze `items`, then canonicalize by transaction name.
#[cfg(test)]
pub(crate) fn entries_for_test(
    items: &[TopLevel],
    universe: &TypeUniverse,
) -> std::collections::BTreeMap<String, String> {
    entries_for_test_mode(items, universe, None)
}

/// Mode-explicit variant of [`entries_for_test`].
#[cfg(test)]
pub(crate) fn entries_for_test_mode(
    items: &[TopLevel],
    universe: &TypeUniverse,
    mode: Option<AccelMode>,
) -> std::collections::BTreeMap<String, String> {
    analyze(items, Some(universe), mode)
        .iter()
        .map(|(name, entry)| (name.clone(), canonical_entry(entry)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn txn_with(name: &str, pre: Expr, body: Vec<Statement>) -> TopLevel {
        TopLevel::Transaction(Transaction {
            variadic_param: None,
            name: name.to_string(),
            is_reactive: true,
            is_async: false,
            type_params: vec![],
            parameters: vec![],
            output_type: None,
            outputs: vec![],
            contract: Contract {
                pre_condition: pre,
                post_condition: Expr::Bool(true),
                watchdog: None,
                span: None,
                explicit: true,
                post_authority: false,
            },
            body,
            metadata: HashMap::new(),
            derivation: None,
            modifiers: vec![Annotation {
                name: "accel".into(),
                value: None,
            }],
            span: None,
            doc: None,
        })
    }

    fn pre_lt(var: &str, bound: Expr) -> Expr {
        Expr::BinaryOp(
            BinaryOpKind::Lt,
            Box::new(Expr::Identifier(var.to_string())),
            Box::new(bound),
        )
    }

    fn state(items: &mut Vec<TopLevel>) {
        items.push(TopLevel::StateDecl(StateDecl {
            name: "px".into(),
            ty: Type::Vector(Box::new(Type::Custom("Float".into())), vec![]),
            span: None,
        }));
        items.push(TopLevel::StateDecl(StateDecl {
            name: "dv".into(),
            ty: Type::Vector(Box::new(Type::Custom("Float".into())), vec![]),
            span: None,
        }));
        items.push(TopLevel::StateDecl(StateDecl {
            name: "nb".into(),
            ty: Type::int(),
            span: None,
        }));
        // Design A: the work-item counter is a REAL state field, declared 0
        // and incremented in the body.
        items.push(TopLevel::StateDecl(StateDecl {
            name: "i".into(),
            ty: Type::int(),
            span: None,
        }));
    }

    /// `i = i + 1` — the counter advance of the native counted loop.
    fn inc_i() -> Statement {
        Statement::Assign(
            Expr::Identifier("i".into()),
            Expr::BinaryOp(
                BinaryOpKind::Add,
                Box::new(Expr::Identifier("i".into())),
                Box::new(Expr::Decimal(1)),
            ),
        )
    }

    /// Append the counter advance to a kernel body.
    fn with_inc(mut stmts: Vec<Statement>) -> Vec<Statement> {
        stmts.push(inc_i());
        stmts
    }

    fn universe() -> TypeUniverse {
        // Primordials (Int/Float/Bool/Char/...) carry Cast.<Category> props,
        // so protocol_category resolves flatness without stdlib.
        TypeUniverse::new()
    }

    fn entry<'a>(map: &'a HashMap<String, AccelEntry>, name: &str) -> &'a AccelEntry {
        map.get(name)
            .unwrap_or_else(|| panic!("no entry for {name}"))
    }

    // ── eligibility: bound ────────────────────────────────────────

    #[test]
    fn bound_requires_lt_precondition() {
        let mut items = vec![];
        state(&mut items);
        let body = vec![
            Statement::Assign(
                Expr::Index(
                    Box::new(Expr::Identifier("dv".into())),
                    Box::new(Expr::Identifier("i".into())),
                ),
                Expr::Decimal(1),
            ),
            inc_i(),
        ];
        items.push(txn_with(
            "ok",
            pre_lt("i", Expr::Identifier("nb".into())),
            body.clone(),
        ));
        // Non-`[i < N]` precondition → ineligible.
        items.push(txn_with("bad", Expr::Bool(true), body));
        let map = analyze(&items, Some(&universe()), None);
        assert!(entry(&map, "ok").shape.eligible);
        assert!(!entry(&map, "bad").shape.eligible);
        assert!(
            entry(&map, "bad")
                .shape
                .reasons
                .iter()
                .any(|r| r.contains("[i < N]"))
        );
    }

    #[test]
    fn counter_must_be_a_state_field() {
        // Design A: the bound variable is a REAL state counter (let i: Int = 0),
        // never a virtual index.
        let mut items = vec![];
        state(&mut items);
        // Use `k` (not declared) as the bound var → ineligible.
        let body = vec![
            Statement::Assign(
                Expr::Index(
                    Box::new(Expr::Identifier("dv".into())),
                    Box::new(Expr::Identifier("k".into())),
                ),
                Expr::Decimal(1),
            ),
            Statement::Assign(
                Expr::Identifier("k".into()),
                Expr::BinaryOp(
                    BinaryOpKind::Add,
                    Box::new(Expr::Identifier("k".into())),
                    Box::new(Expr::Decimal(1)),
                ),
            ),
        ];
        items.push(txn_with(
            "t",
            pre_lt("k", Expr::Identifier("nb".into())),
            body,
        ));
        let map = analyze(&items, Some(&universe()), None);
        let e = entry(&map, "t");
        assert!(!e.shape.eligible, "undeclared counter must be rejected");
        assert!(
            e.shape
                .reasons
                .iter()
                .any(|r| r.contains("not a state counter"))
        );
    }

    #[test]
    fn counter_must_increment_in_body() {
        // Design A: the counter must advance (`i = i + 1`) — a `[i < N]` bound
        // over a never-incremented counter would never terminate.
        let mut items = vec![];
        state(&mut items);
        let body = vec![Statement::Assign(
            Expr::Index(
                Box::new(Expr::Identifier("dv".into())),
                Box::new(Expr::Identifier("i".into())),
            ),
            Expr::Decimal(1),
        )];
        items.push(txn_with(
            "t",
            pre_lt("i", Expr::Identifier("nb".into())),
            body,
        ));
        let map = analyze(&items, Some(&universe()), None);
        let e = entry(&map, "t");
        assert!(
            !e.shape.eligible,
            "never-incremented counter must be rejected"
        );
        assert!(
            e.shape
                .reasons
                .iter()
                .any(|r| r.contains("never incremented"))
        );
    }

    // ── eligibility: write disjointness ───────────────────────────

    #[test]
    fn array_write_must_be_affine_in_index() {
        let mut items = vec![];
        state(&mut items);
        let ok_body = vec![
            Statement::Assign(
                Expr::Index(
                    Box::new(Expr::Identifier("dv".into())),
                    Box::new(Expr::Identifier("i".into())),
                ),
                Expr::Decimal(1),
            ),
            inc_i(),
        ];
        // a[0] — constant slot written by every work-item → cross-work-item.
        let cross_body = vec![
            Statement::Assign(
                Expr::Index(
                    Box::new(Expr::Identifier("dv".into())),
                    Box::new(Expr::Decimal(0)),
                ),
                Expr::Decimal(1),
            ),
            inc_i(),
        ];
        // a[j] with free j → not affine in i → cross-work-item.
        let free_j = vec![
            Statement::Assign(
                Expr::Index(
                    Box::new(Expr::Identifier("dv".into())),
                    Box::new(Expr::Identifier("j".into())),
                ),
                Expr::Decimal(1),
            ),
            inc_i(),
        ];
        let pre = pre_lt("i", Expr::Identifier("nb".into()));
        items.push(txn_with("affine", pre.clone(), ok_body));
        items.push(txn_with("const_slot", pre.clone(), cross_body));
        items.push(txn_with("free_j", pre, free_j));
        let map = analyze(&items, Some(&universe()), None);
        assert!(entry(&map, "affine").shape.eligible);
        assert!(!entry(&map, "const_slot").shape.eligible);
        assert!(!entry(&map, "free_j").shape.eligible);
    }

    // ── element-addressed atomics (plan 2026-10-01-atomic-element-rmw.md) ──

    #[test]
    fn atomic_target_is_read_write_and_eligible() {
        let mut items = vec![];
        state(&mut items);
        items.push(TopLevel::StateDecl(StateDecl {
            name: "total".into(),
            ty: Type::Vector(Box::new(Type::Custom("Int".into())), vec![]),
            span: None,
        }));
        // A constant-slot atomic — the SAME slot written by every work
        // item. The disjoint-write proof does not apply: the call IS the
        // Rule-22 classification (concurrent by contract).
        let body = vec![
            Statement::Let {
                name: "acc_old".into(),
                names: vec![],
                ty: None,
                expr: Some(Expr::Call(
                    "AtomicAddAt#".into(),
                    vec![
                        Expr::Identifier("total".into()),
                        Expr::Decimal(0),
                        Expr::Decimal(1),
                    ],
                    None,
                )),
                modifiers: vec![],
            },
            inc_i(),
        ];
        items.push(txn_with(
            "acc",
            pre_lt("i", Expr::Identifier("nb".into())),
            body,
        ));
        let map = analyze(&items, Some(&universe()), None);
        let e = entry(&map, "acc");
        assert!(e.shape.eligible, "reasons: {:?}", e.shape.reasons);
        assert!(
            e.shape.read_buffers.contains(&"total".to_string())
                && e.shape.write_buffers.contains(&"total".to_string()),
            "the target is BOTH read and write: reads {:?} writes {:?}",
            e.shape.read_buffers,
            e.shape.write_buffers
        );
        assert!(
            !e.shape.scalar_ins.contains(&"total".to_string()),
            "the target must not leak into scalar inputs: {:?}",
            e.shape.scalar_ins
        );
    }

    #[test]
    fn scalar_state_write_is_host_not_kernel() {
        let mut items = vec![];
        state(&mut items);
        // count = count + 1 is loop bookkeeping → host; dv[i] = 1 is kernel.
        let body = vec![
            Statement::Assign(
                Expr::Index(
                    Box::new(Expr::Identifier("dv".into())),
                    Box::new(Expr::Identifier("i".into())),
                ),
                Expr::Decimal(1),
            ),
            inc_i(),
            Statement::Assign(
                Expr::Identifier("nb".into()),
                Expr::BinaryOp(
                    BinaryOpKind::Add,
                    Box::new(Expr::Identifier("nb".into())),
                    Box::new(Expr::Decimal(1)),
                ),
            ),
        ];
        items.push(txn_with(
            "t",
            pre_lt("i", Expr::Identifier("nb".into())),
            body,
        ));
        let map = analyze(&items, Some(&universe()), None);
        let e = entry(&map, "t");
        assert!(e.shape.eligible);
        assert_eq!(e.shape.kernel_stmts.len(), 1);
        assert_eq!(
            e.shape.host_stmts.len(),
            2,
            "i = i + 1 and nb = nb + 1 are host"
        );
    }

    // ── eligibility: purity ───────────────────────────────────────

    #[test]
    fn call_rejects_kernel() {
        let mut items = vec![];
        state(&mut items);
        let body = vec![Statement::Assign(
            Expr::Index(
                Box::new(Expr::Identifier("dv".into())),
                Box::new(Expr::Identifier("i".into())),
            ),
            Expr::Call("println!".into(), vec![Expr::Decimal(1)], None),
        )];
        items.push(txn_with(
            "t",
            pre_lt("i", Expr::Identifier("nb".into())),
            with_inc(body),
        ));
        let map = analyze(&items, Some(&universe()), None);
        assert!(!entry(&map, "t").shape.eligible);
        assert!(
            entry(&map, "t")
                .shape
                .reasons
                .iter()
                .any(|r| r.contains("no offloadable statements"))
        );
    }

    // ── eligibility: flat types ───────────────────────────────────

    #[test]
    fn string_array_rejects_kernel() {
        let mut items = vec![];
        state(&mut items);
        // Add a String[] state array written by the kernel → not flat.
        items.push(TopLevel::StateDecl(StateDecl {
            name: "ss".into(),
            ty: Type::Vector(Box::new(Type::string()), vec![]),
            span: None,
        }));
        let body = vec![Statement::Assign(
            Expr::Index(
                Box::new(Expr::Identifier("ss".into())),
                Box::new(Expr::Identifier("i".into())),
            ),
            Expr::Identifier("x".into()),
        )];
        items.push(txn_with(
            "t",
            pre_lt("i", Expr::Identifier("nb".into())),
            with_inc(body),
        ));
        let map = analyze(&items, Some(&universe()), None);
        let e = entry(&map, "t");
        assert!(!e.shape.eligible);
        assert!(
            e.shape
                .reasons
                .iter()
                .any(|r| r.contains("not a flat scalar"))
        );
    }

    // ── decisions ─────────────────────────────────────────────────

    #[test]
    fn runtime_bound_is_probe() {
        let mut items = vec![];
        state(&mut items);
        let body = vec![
            Statement::Assign(
                Expr::Index(
                    Box::new(Expr::Identifier("dv".into())),
                    Box::new(Expr::Identifier("i".into())),
                ),
                Expr::Decimal(1),
            ),
            inc_i(),
        ];
        // `[i < nb]` with nb a runtime state scalar → Probe (try mode).
        items.push(txn_with(
            "t",
            pre_lt("i", Expr::Identifier("nb".into())),
            body,
        ));
        let map = analyze(&items, Some(&universe()), None);
        let e = entry(&map, "t");
        assert!(e.shape.eligible);
        assert_eq!(e.decision, AccelDecision::Probe);
    }

    #[test]
    fn const_bound_below_crossover_is_cpu() {
        let mut items = vec![];
        state(&mut items);
        items.push(TopLevel::Constant(Constant {
            name: "N".into(),
            ty_explicit: true,
            ty: Type::int(),
            expr: Expr::Decimal(4),
            section: None,
        }));
        let body = vec![
            Statement::Assign(
                Expr::Index(
                    Box::new(Expr::Identifier("dv".into())),
                    Box::new(Expr::Identifier("i".into())),
                ),
                Expr::Decimal(1),
            ),
            inc_i(),
        ];
        items.push(txn_with(
            "t",
            pre_lt("i", Expr::Identifier("N".into())),
            body,
        ));
        let map = analyze(&items, Some(&universe()), None);
        // N=4 below the PCIe crossover → CPU.
        assert_eq!(entry(&map, "t").decision, AccelDecision::Cpu);
    }

    #[test]
    fn forced_body_skips_speedup_gate() {
        let mut items = vec![];
        state(&mut items);
        // const bound below crossover (would be Cpu in try mode)…
        items.push(TopLevel::Constant(Constant {
            name: "nb".into(),
            ty_explicit: true,
            ty: Type::int(),
            expr: Expr::Decimal(4),
            section: None,
        }));
        // …but the body is accel-keyword-marked and the policy is force → Gpu.
        let body = vec![
            Statement::Assign(
                Expr::Index(
                    Box::new(Expr::Identifier("dv".into())),
                    Box::new(Expr::Identifier("i".into())),
                ),
                Expr::Decimal(1),
            ),
            inc_i(),
        ];
        items.push(txn_with(
            "t",
            pre_lt("i", Expr::Identifier("nb".into())),
            body,
        ));
        let map = analyze(&items, Some(&universe()), Some(AccelMode::Force));
        let e = entry(&map, "t");
        assert!(e.forced);
        assert_eq!(e.decision, AccelDecision::Gpu);
    }

    #[test]
    fn try_all_targets_unmarked_body() {
        let mut items = vec![];
        state(&mut items);
        let body = vec![
            Statement::Assign(
                Expr::Index(
                    Box::new(Expr::Identifier("dv".into())),
                    Box::new(Expr::Identifier("i".into())),
                ),
                Expr::Decimal(1),
            ),
            inc_i(),
        ];
        // No accel modifier on the txn itself.
        let mut t = match txn_with("t", pre_lt("i", Expr::Identifier("nb".into())), body) {
            TopLevel::Transaction(t) => t,
            _ => unreachable!(),
        };
        t.modifiers.clear();
        items.push(TopLevel::Transaction(t));
        let map = analyze(&items, Some(&universe()), Some(AccelMode::TryAll));
        assert!(map.contains_key("t"), "try_all must target unmarked bodies");
        assert_eq!(entry(&map, "t").decision, AccelDecision::Probe);
    }

    #[test]
    fn absent_mode_targets_only_marked() {
        let mut items = vec![];
        state(&mut items);
        let body = vec![
            Statement::Assign(
                Expr::Index(
                    Box::new(Expr::Identifier("dv".into())),
                    Box::new(Expr::Identifier("i".into())),
                ),
                Expr::Decimal(1),
            ),
            inc_i(),
        ];
        let mut t = match txn_with("t", pre_lt("i", Expr::Identifier("nb".into())), body) {
            TopLevel::Transaction(t) => t,
            _ => unreachable!(),
        };
        t.modifiers.clear();
        items.push(TopLevel::Transaction(t));
        // No module key → absent → unmarked body is not a candidate.
        let map = analyze(&items, Some(&universe()), None);
        assert!(!map.contains_key("t"));
    }

    // ── 2D dispatch geometry (plan 2026-08-31-gpu-next §2b) ──────

    #[test]
    fn shift_mask_body_sets_work_cols() {
        let mut items = vec![];
        state(&mut items);
        // pairs-style body: row = i >> 12, col = i & 4095 → cols = 4096.
        let body = vec![
            Statement::Assign(
                Expr::Index(
                    Box::new(Expr::Identifier("dv".into())),
                    Box::new(Expr::Identifier("i".into())),
                ),
                Expr::Index(
                    Box::new(Expr::Identifier("sv".into())),
                    Box::new(Expr::BinaryOp(
                        BinaryOpKind::Shr,
                        Box::new(Expr::Identifier("i".into())),
                        Box::new(Expr::Decimal(12)),
                    )),
                ),
            ),
            inc_i(),
        ];
        items.push(txn_with(
            "pairs",
            pre_lt("i", Expr::Identifier("nb".into())),
            body,
        ));
        let map = analyze(&items, Some(&universe()), None);
        assert_eq!(entry(&map, "pairs").shape.work_cols, Some(4096));
    }

    #[test]
    fn plain_body_stays_1d() {
        let mut items = vec![];
        state(&mut items);
        let body = vec![
            Statement::Assign(
                Expr::Index(
                    Box::new(Expr::Identifier("dv".into())),
                    Box::new(Expr::Identifier("i".into())),
                ),
                Expr::Decimal(1),
            ),
            inc_i(),
        ];
        items.push(txn_with(
            "flat",
            pre_lt("i", Expr::Identifier("nb".into())),
            body,
        ));
        let map = analyze(&items, Some(&universe()), None);
        assert_eq!(entry(&map, "flat").shape.work_cols, None);
    }

    #[test]
    fn conflicting_masks_poison_detection() {
        // A shift says cols = 4096; a mask says 1024 → no 2D claim.
        let mut items = vec![];
        state(&mut items);
        let idx = |e: Expr| Expr::Index(Box::new(Expr::Identifier("sv".into())), Box::new(e));
        let body = vec![
            Statement::Assign(
                idx(Expr::BinaryOp(
                    BinaryOpKind::Shr,
                    Box::new(Expr::Identifier("i".into())),
                    Box::new(Expr::Decimal(12)),
                )),
                Expr::Decimal(1),
            ),
            Statement::Assign(
                idx(Expr::BinaryOp(
                    BinaryOpKind::BitAnd,
                    Box::new(Expr::Identifier("i".into())),
                    Box::new(Expr::Decimal(1023)),
                )),
                Expr::Decimal(2),
            ),
            inc_i(),
        ];
        items.push(txn_with(
            "mix",
            pre_lt("i", Expr::Identifier("nb".into())),
            body,
        ));
        let map = analyze(&items, Some(&universe()), None);
        assert_eq!(entry(&map, "mix").shape.work_cols, None);
    }

    // ── M2 deferred normalizer (2026-09-20, plan gpu-dialect-beyond-cuda) ──

    fn ident(n: &str) -> Expr {
        Expr::Identifier(n.into())
    }

    fn fidx(buf: &str, i: &str) -> Expr {
        Expr::Index(Box::new(ident(buf)), Box::new(ident(i)))
    }

    fn add_e(a: Expr, b: Expr) -> Expr {
        Expr::BinaryOp(BinaryOpKind::Add, Box::new(a), Box::new(b))
    }

    fn div_e(a: Expr, b: Expr) -> Expr {
        Expr::BinaryOp(BinaryOpKind::Div, Box::new(a), Box::new(b))
    }

    fn let_zero(name: &str) -> Statement {
        Statement::Let {
            name: name.into(),
            names: vec![],
            ty: None,
            expr: Some(Expr::Decimal(0)),
            modifiers: vec![],
        }
    }

    fn foreach(item: &str, end: Expr, body: Vec<Statement>) -> Statement {
        Statement::Foreach {
            item: item.into(),
            list: Box::new(Expr::Range {
                start: Box::new(Expr::Decimal(0)),
                end: Box::new(end),
                inclusive: false,
            }),
            body,
            modifiers: vec![],
        }
    }

    #[test]
    fn deferred_normalize_attention_2pass_form() {
        // acc loop accumulating l, then a_out[..d..] = acc[..d..] / l.
        let stmts = vec![
            let_zero("l"),
            foreach(
                "j",
                ident("NKV"),
                vec![Statement::Assign(ident("l"), add_e(ident("l"), ident("p")))],
            ),
            foreach(
                "d",
                ident("D"),
                vec![Statement::Assign(
                    fidx("a_out", "d"),
                    div_e(fidx("acc", "d"), ident("l")),
                )],
            ),
        ];
        let info = detect_deferred_normalizer(&stmts, "h").expect("2-pass form must match");
        assert_eq!(info.denominator, "l");
        assert_eq!(info.acc_buf, "acc");
        assert_eq!(info.out_buf, "a_out");
        assert_eq!(info.normalize_var, "d");
        assert_eq!(info.normalize_end, ident("D"));
    }

    #[test]
    fn deferred_normalize_computed_numerator_has_empty_acc() {
        // Row-softmax numerator: out[..c..] = Exp#(row[..c..] - m) / s — the
        // numerator is a computed expression, so no accumulator buffer.
        let num = Expr::Call(
            "Exp#".into(),
            vec![add_e(fidx("row", "c"), ident("m"))],
            None,
        );
        let stmts = vec![
            let_zero("s"),
            foreach(
                "c",
                ident("C"),
                vec![Statement::Assign(
                    ident("s"),
                    add_e(ident("s"), num.clone()),
                )],
            ),
            foreach(
                "c",
                ident("C"),
                vec![Statement::Assign(fidx("out", "c"), div_e(num, ident("s")))],
            ),
        ];
        let info = detect_deferred_normalizer(&stmts, "i").expect("softmax form must match");
        assert_eq!(info.denominator, "s");
        assert_eq!(info.acc_buf, "", "computed numerator ⇒ no acc buffer");
        assert_eq!(info.out_buf, "out");
    }

    #[test]
    fn deferred_normalize_rejects_two_writer_loops() {
        let stmts = vec![
            let_zero("l"),
            foreach(
                "j",
                ident("N"),
                vec![Statement::Assign(ident("l"), add_e(ident("l"), ident("a")))],
            ),
            foreach(
                "j",
                ident("N"),
                vec![Statement::Assign(ident("l"), add_e(ident("l"), ident("b")))],
            ),
            foreach(
                "d",
                ident("N"),
                vec![Statement::Assign(
                    fidx("out", "d"),
                    div_e(fidx("x", "d"), ident("l")),
                )],
            ),
        ];
        assert!(
            detect_deferred_normalizer(&stmts, "i").is_none(),
            "two accumulating loops break the single-writer proof"
        );
    }

    #[test]
    fn deferred_normalize_rejects_non_additive_merge() {
        // l = l * 2 — multiplication is not the +-merge the deferral needs.
        let mul = |a: Expr, b: Expr| Expr::BinaryOp(BinaryOpKind::Mul, Box::new(a), Box::new(b));
        let stmts = vec![
            let_zero("l"),
            foreach(
                "j",
                ident("N"),
                vec![Statement::Assign(
                    ident("l"),
                    mul(ident("l"), Expr::Decimal(2)),
                )],
            ),
            foreach(
                "d",
                ident("N"),
                vec![Statement::Assign(
                    fidx("out", "d"),
                    div_e(fidx("x", "d"), ident("l")),
                )],
            ),
        ];
        assert!(detect_deferred_normalizer(&stmts, "i").is_none());
    }

    #[test]
    fn deferred_normalize_rejects_circular_numerator() {
        // Exp#(x - l) / l reads the denominator inside the numerator.
        let num = Expr::Call(
            "Exp#".into(),
            vec![Expr::BinaryOp(
                BinaryOpKind::Sub,
                Box::new(fidx("x", "d")),
                Box::new(ident("l")),
            )],
            None,
        );
        let stmts = vec![
            let_zero("l"),
            foreach(
                "j",
                ident("N"),
                vec![Statement::Assign(ident("l"), add_e(ident("l"), ident("p")))],
            ),
            foreach(
                "d",
                ident("N"),
                vec![Statement::Assign(fidx("out", "d"), div_e(num, ident("l")))],
            ),
        ];
        assert!(detect_deferred_normalizer(&stmts, "i").is_none());
    }

    #[test]
    fn deferred_normalize_skips_intermediate_loop() {
        // A non-div fill pass between the accumulator and the normalize
        // loop is skipped, not fatal.
        let stmts = vec![
            let_zero("l"),
            foreach(
                "j",
                ident("N"),
                vec![Statement::Assign(
                    ident("l"),
                    add_e(ident("l"), fidx("a", "j")),
                )],
            ),
            foreach(
                "j",
                ident("N"),
                vec![Statement::Assign(fidx("raw", "j"), mul_by(fidx("a", "j")))],
            ),
            foreach(
                "j",
                ident("N"),
                vec![Statement::Assign(
                    fidx("out", "j"),
                    div_e(fidx("raw", "j"), ident("l")),
                )],
            ),
        ];
        let info = detect_deferred_normalizer(&stmts, "r").expect("must skip the fill pass");
        assert_eq!(info.out_buf, "out");
        assert_eq!(info.acc_buf, "raw");
    }

    fn mul_by(e: Expr) -> Expr {
        Expr::BinaryOp(BinaryOpKind::Mul, Box::new(e), Box::new(Expr::Float(2.0)))
    }

    #[test]
    fn deferred_normalize_rejects_top_level_den_write() {
        // A scalar re-assign outside any loop breaks loop-completedness.
        let stmts = vec![
            let_zero("l"),
            foreach(
                "j",
                ident("N"),
                vec![Statement::Assign(
                    ident("l"),
                    add_e(ident("l"), fidx("a", "j")),
                )],
            ),
            foreach(
                "d",
                ident("N"),
                vec![Statement::Assign(
                    fidx("out", "d"),
                    div_e(fidx("x", "d"), ident("l")),
                )],
            ),
            Statement::Assign(ident("l"), add_e(ident("l"), Expr::Decimal(1))),
        ];
        assert!(detect_deferred_normalizer(&stmts, "i").is_none());
    }

    #[test]
    fn deferred_normalize_wired_through_analyze() {
        // Full path: an eligible kernel with the deferred form carries the
        // proof on its KernelShape (the backend dispatch consumes this).
        let mut items = vec![];
        state(&mut items);
        let body = vec![
            let_zero("l"),
            foreach(
                "j",
                Expr::Decimal(64),
                vec![Statement::Assign(
                    ident("l"),
                    add_e(ident("l"), fidx("px", "j")),
                )],
            ),
            foreach(
                "j",
                Expr::Decimal(64),
                vec![Statement::Assign(
                    // The write must be affine in the work-item counter
                    // (i * 64 + j) — element-local writes are host-only.
                    Expr::Index(
                        Box::new(ident("dv")),
                        Box::new(add_e(
                            Expr::BinaryOp(
                                BinaryOpKind::Mul,
                                Box::new(ident("i")),
                                Box::new(Expr::Decimal(64)),
                            ),
                            ident("j"),
                        )),
                    ),
                    div_e(fidx("px", "j"), ident("l")),
                )],
            ),
            inc_i(),
        ];
        items.push(txn_with(
            "t",
            pre_lt("i", Expr::Identifier("nb".into())),
            body,
        ));
        let map = analyze(&items, Some(&universe()), None);
        let e = entry(&map, "t");
        assert!(
            e.shape.eligible,
            "kernel must stay eligible: {:?}",
            e.shape.reasons
        );
        let info = e
            .shape
            .deferred_normalize
            .clone()
            .expect("eligible kernel must carry the deferred-normalize proof");
        assert_eq!(info.denominator, "l");
        assert_eq!(info.out_buf, "dv");
        assert_eq!(info.normalize_var, "j");
    }
}

/// Resident-launch safety verdict (plan gpu-backend-hardening Track B).
///
/// The resident path leaves results in VRAM between launches — the staging
/// window holds stale array data by design (only scalars are dirty-pushed).
/// A program may use resident launches only when EVERY array field any
/// kernel touches is KERNEL-PINNED: all of its readers and writers in the
/// whole program are eligible accel kernel bodies. Any host-side access (a
/// non-accel node body, an accel txn's partitioned-out host statements, a
/// contract, a defn) forces the full-copy path for the WHOLE program —
/// mixed resident/full-copy is unsound (a full-copy launch packs the stale
/// staging into VRAM and unpacks it back over host state).
pub struct ResidentVerdict {
    /// Every eligible accel kernel may emit resident launches.
    pub resident_ok: bool,
    /// The first host-side array access that forced full-copy, as
    /// (field, where) evidence for the diagnostic.
    pub blocker: Option<(String, String)>,
}

/// Compute the verdict: walk every non-kernel statement context in the
/// program (host partitions of accel bodies, non-accel txns, defns,
/// contracts — top-level `let` initializers are EXCLUDED: they are the
/// seed the first resident launch pushes, not between-launch reads) and
/// flag any state-ARRAY access on a field a kernel touches. Scalars are
/// safe by the dirty-sync design (pushed before every launch; the host
/// copy is the authority for counters).
/// Build the program info for the resident-safety walk (pub(crate) entry —
/// the info type is internal to this module's walkers).
pub(crate) fn build_program_info(items: &[TopLevel]) -> ProgramInfo {
    ProgramInfo::build(items)
}

// pub(crate): ProgramInfo is module-internal — visibility must not
// exceed the parameter type (private_interfaces lint).
pub(crate) fn analyze_resident_safety(
    items: &[TopLevel],
    accel: &HashMap<String, AccelEntry>,
    info: &ProgramInfo,
    universe: &TypeUniverse,
) -> ResidentVerdict {
    let diagnostic = std::env::var("BRIEV_RESIDENT_BLOCKERS").as_deref() == Ok("1");
    let (verdict, inventory) =
        analyze_resident_safety_with_inventory(items, accel, info, universe, diagnostic);
    for (field, owner) in inventory {
        eprintln!("resident_blocker field={field:?} owner={owner:?}");
    }
    verdict
}

/// Diagnostic companion: returns the verdict plus the first host-side
/// blocker for each kernel-touched array field. The verdict and its
/// `blocker` are unchanged; the inventory is diagnostic-only.
pub(crate) fn analyze_resident_safety_with_inventory(
    items: &[TopLevel],
    accel: &HashMap<String, AccelEntry>,
    info: &ProgramInfo,
    universe: &TypeUniverse,
    diagnostic: bool,
) -> (ResidentVerdict, std::collections::BTreeMap<String, String>) {
    // The arrays any eligible kernel touches — only these matter.
    let mut kernel_arrays: HashSet<String> = HashSet::new();
    for entry in accel.values() {
        if !entry.shape.eligible {
            continue;
        }
        for f in entry
            .shape
            .read_buffers
            .iter()
            .chain(entry.shape.write_buffers.iter())
        {
            kernel_arrays.insert(f.clone());
        }
    }
    if kernel_arrays.is_empty() {
        return (
            ResidentVerdict {
                resident_ok: false,
                blocker: None,
            },
            std::collections::BTreeMap::new(),
        );
    }

    let mut blocker: Option<(String, String)> = None;
    let mut blocker_by_field = std::collections::BTreeMap::new();
    let mut host_touch = |field: &str, ctx_name: &str, blocker: &mut Option<(String, String)>| {
        if !kernel_arrays.contains(field) {
            return;
        }
        if diagnostic {
            blocker_by_field
                .entry(field.to_string())
                .or_insert_with(|| ctx_name.to_string());
        }
        if blocker.is_none() {
            *blocker = Some((field.to_string(), ctx_name.to_string()));
        }
    };

    for item in items {
        match item {
            TopLevel::Transaction(t) => {
                walk_txn_host_accesses(t, accel, info, &mut host_touch, &mut blocker);
            }
            TopLevel::Definition(d) => {
                // Conservative: defns may be called from any host context.
                collect_host_array_accesses(
                    &d.body,
                    info,
                    &format!("defn {}", d.name),
                    &mut host_touch,
                    &mut blocker,
                );
            }
            _ => {}
        }
    }

    let _ = universe;
    (
        ResidentVerdict {
            resident_ok: blocker.is_none(),
            blocker,
        },
        blocker_by_field,
    )
}

/// Host-side accesses of one transaction: eligible kernels contribute their
/// PARTITIONED-OUT host statements; anything else is host code wholesale.
/// Contracts are always host-side (they run around the body).
fn walk_txn_host_accesses(
    t: &crate::ast::top::Transaction,
    accel: &HashMap<String, AccelEntry>,
    info: &ProgramInfo,
    host_touch: &mut dyn FnMut(&str, &str, &mut Option<(String, String)>),
    blocker: &mut Option<(String, String)>,
) {
    let entry = accel.get(&t.name);
    let eligible = entry.map_or(false, |e| e.shape.eligible);
    let host_stmts: &[Statement] = if eligible {
        &entry.unwrap().shape.host_stmts
    } else {
        &t.body
    };
    collect_host_array_accesses(host_stmts, info, &t.name, host_touch, blocker);
    // Contracts are Exprs — the expr-level walker applies.
    collect_host_expr_accesses(
        &t.contract.pre_condition,
        info,
        &format!("{}[pre]", t.name),
        host_touch,
        blocker,
    );
    collect_host_expr_accesses(
        &t.contract.post_condition,
        info,
        &format!("{}[post]", t.name),
        host_touch,
        blocker,
    );
}

/// Host-side array-access walker: reuses the kernel buffer walkers (they
/// filter on `info`'s state-field set) and reports ONLY array fields.
fn collect_host_array_accesses(
    stmts: &[Statement],
    info: &ProgramInfo,
    ctx_name: &str,
    host_touch: &mut dyn FnMut(&str, &str, &mut Option<(String, String)>),
    blocker: &mut Option<(String, String)>,
) {
    for s in stmts {
        // collect_stmt_buffers has no Foreach arm (kernel bodies are walked
        // with their own machinery) — descend into foreach bodies here so a
        // host-side `foreach j in 0..K { s = s + a[j]; }` is not invisible.
        if let Statement::Foreach { list, body, .. } = s {
            collect_host_expr_accesses(list, info, ctx_name, host_touch, blocker);
            collect_host_array_accesses(body, info, ctx_name, host_touch, blocker);
            continue;
        }
        let mut reads: HashSet<String> = HashSet::new();
        let mut writes: HashSet<String> = HashSet::new();
        let mut scalars: HashSet<String> = HashSet::new();
        collect_stmt_buffers(s, info, &mut reads, &mut writes, &mut scalars);
        for f in reads.iter().chain(writes.iter()) {
            host_touch(f, ctx_name, blocker);
        }
    }
}

/// Expr-level variant for contracts (pre/post are bare expressions).
fn collect_host_expr_accesses(
    expr: &Expr,
    info: &ProgramInfo,
    ctx_name: &str,
    host_touch: &mut dyn FnMut(&str, &str, &mut Option<(String, String)>),
    blocker: &mut Option<(String, String)>,
) {
    let mut reads: HashSet<String> = HashSet::new();
    let mut writes: HashSet<String> = HashSet::new();
    let mut scalars: HashSet<String> = HashSet::new();
    collect_expr_buffers(expr, info, &mut reads, &mut writes, &mut scalars);
    for f in reads.iter().chain(writes.iter()) {
        host_touch(f, ctx_name, blocker);
    }
}

#[cfg(test)]
mod resident_gate_tests {
    //! Track B regression tests (plan gpu-backend-hardening): the
    //! all-readers-are-kernels gate + the buffer-contract Foreach walk.
    //! The Foreach arm in collect_stmt_buffers was MISSING — every
    //! cooperative kernel's read/write_buffers were empty and the
    //! array_is_flat eligibility checks were vacuous. These tests pin both.

    use super::*;
    use crate::ast::{BinaryOpKind, Type};

    fn build_info(src_state: &[(&str, u64)]) -> ProgramInfo {
        // Minimal items: state decls only (the walker needs array_types).
        let items: Vec<TopLevel> = src_state
            .iter()
            .map(|(name, count)| {
                crate::ast::TopLevel::StateDecl(crate::ast::StateDecl {
                    name: name.to_string(),
                    ty: Type::Vector(
                        Box::new(Type::Custom("Float".into())),
                        vec![Dimension::Anonymous(*count as usize)],
                    ),
                    span: None,
                })
            })
            .collect();
        ProgramInfo::build(&items)
    }

    fn f32_idx(field: &str, idx: &str) -> Expr {
        Expr::Index(
            Box::new(Expr::Identifier(field.into())),
            Box::new(Expr::Identifier(idx.into())),
        )
    }

    /// A minimal Definition with a foreach body over the named fields.
    fn make_defn(name: &str, read_fields: &[&str]) -> TopLevel {
        let body: Vec<Statement> = read_fields
            .iter()
            .map(|f| Statement::Foreach {
                item: "j".into(),
                list: Box::new(Expr::Range {
                    start: Box::new(Expr::Decimal(0)),
                    end: Box::new(Expr::Decimal(64)),
                    inclusive: false,
                }),
                body: vec![Statement::Assign(
                    Expr::Identifier("s".into()),
                    f32_idx(f, "j"),
                )],
                modifiers: vec![],
            })
            .collect();
        TopLevel::Definition(crate::ast::Definition {
            variadic_param: None,
            name: name.into(),
            type_params: vec![],
            parameters: vec![],
            output_type: Some(crate::ast::OutputType::Single(Type::Custom("Float".into()))),
            outputs: vec![],
            contract: crate::ast::Contract {
                pre_condition: Expr::Bool(true),
                post_condition: Expr::Bool(true),
                watchdog: None,
                span: None,
                explicit: false,
                post_authority: false,
            },
            body,
            metadata: Default::default(),
            derivation: None,
            modifiers: vec![],
            annotations: vec![],
            span: None,
            doc: None,
        })
    }

    fn make_mutation_defn(name: &str, field: &str, zero: bool) -> TopLevel {
        let mut top = make_defn(name, &[field]);
        if let TopLevel::Definition(def) = &mut top {
            let end = if zero { 0 } else { 64 };
            def.body = vec![Statement::Foreach {
                item: "j".into(),
                list: Box::new(Expr::Range {
                    start: Box::new(Expr::Decimal(0)),
                    end: Box::new(Expr::Decimal(end)),
                    inclusive: false,
                }),
                body: vec![Statement::Assign(f32_idx(field, "j"), Expr::Decimal(0))],
                modifiers: vec![],
            }];
        }
        top
    }

    /// An eligible kernel entry over the given arrays.
    fn kernel_entry(reads: &[&str], writes: &[&str]) -> AccelEntry {
        let mut shape = crate::analysis::accel::KernelShape {
            index_var: String::new(),
            count_expr: None,
            kernel_stmts: Vec::new(),
            host_stmts: Vec::new(),
            read_buffers: Vec::new(),
            write_buffers: Vec::new(),
            scalar_ins: Vec::new(),
            eligible: false,
            reasons: Vec::new(),
            work_cols: None,
            reduction: None,
            deferred_normalize: None,
            idiom_lane: false,
            approx_declared: false,
            exact_declared: false,
        };
        shape.eligible = true;
        shape.read_buffers = reads.iter().map(|s| s.to_string()).collect();
        shape.write_buffers = writes.iter().map(|s| s.to_string()).collect();
        AccelEntry {
            shape,
            decision: AccelDecision::Gpu,
            forced: true,
            mode: AccelMode::Force,
        }
    }

    /// THE regression: a cooperative kernel's foreach body reads must land
    /// in read_buffers. Before the Foreach arm, read_buffers was EMPTY and
    /// the flatness checks were vacuous.
    #[test]
    fn foreach_body_reads_reach_read_buffers() {
        let info = build_info(&[("a", 4096)]);
        let body = vec![Statement::Assign(
            Expr::Identifier("acc".into()),
            Expr::BinaryOp(
                BinaryOpKind::Add,
                Box::new(Expr::Identifier("acc".into())),
                Box::new(f32_idx("a", "k")),
            ),
        )];
        // Wrap in the foreach the partitioner would keep in kernel_stmts.
        let stmts = vec![Statement::Foreach {
            item: "k".into(),
            list: Box::new(Expr::Range {
                start: Box::new(Expr::Decimal(0)),
                end: Box::new(Expr::Decimal(64)),
                inclusive: false,
            }),
            body,
            modifiers: vec![],
        }];
        let (reads, _writes, _scalars) = collect_buffers(&stmts, &info);
        assert_eq!(
            reads,
            vec!["a".to_string()],
            "foreach-body reads MUST reach read_buffers (the vacuous-contracts bug)"
        );
    }

    /// The gate: a program whose defn reads a kernel array forces full-copy.
    #[test]
    fn host_defn_read_blocks_resident() {
        let universe = crate::type_universe::TypeUniverse::new();
        // State decls + a defn that reads `a`.
        let state = |name: &str, count: u64| {
            crate::ast::TopLevel::StateDecl(crate::ast::StateDecl {
                name: name.into(),
                ty: Type::Vector(
                    Box::new(Type::Custom("Float".into())),
                    vec![Dimension::Anonymous(count as usize)],
                ),
                span: None,
            })
        };
        let items = vec![
            state("a", 4096),
            state("x", 64),
            state("y", 64),
            make_defn("peek", &["a"]),
        ];
        let info = ProgramInfo::build(&items);
        // A kernel entry touching a/x/y.
        let mut accel = std::collections::HashMap::new();
        accel.insert("gemv".to_string(), kernel_entry(&["a", "x"], &["y"]));
        let verdict = analyze_resident_safety(&items, &accel, &info, &universe);
        assert!(!verdict.resident_ok, "defn array read must force full-copy");
        assert_eq!(
            verdict.blocker.as_ref().map(|(f, _)| f.as_str()),
            Some("a"),
            "the blocker names the field"
        );
    }

    #[test]
    fn host_read_only_blocks_residency_for_shared_buffers() {
        let universe = crate::type_universe::TypeUniverse::new();
        let info = build_info(&[("a", 4096), ("b", 4096), ("other", 4096)]);
        let accel =
            std::collections::HashMap::from([("compute".into(), kernel_entry(&["a"], &["b"]))]);
        for (field, expected) in [("other", None), ("b", Some("b"))] {
            let items = [make_defn("peek", &[field])];
            let verdict = analyze_resident_safety(&items, &accel, &info, &universe);
            assert_eq!(verdict.resident_ok, expected.is_none(), "read {field}");
            assert_eq!(verdict.blocker.as_ref().map(|(f, _)| f.as_str()), expected);
        }
    }

    /// The gate: a program with NO host-side array access is resident-ok.
    #[test]
    fn kernel_only_program_is_resident_ok() {
        let universe = crate::type_universe::TypeUniverse::new();
        let state = |name: &str, count: u64| {
            crate::ast::TopLevel::StateDecl(crate::ast::StateDecl {
                name: name.into(),
                ty: Type::Vector(
                    Box::new(Type::Custom("Float".into())),
                    vec![Dimension::Anonymous(count as usize)],
                ),
                span: None,
            })
        };
        let items = vec![state("a", 4096), state("x", 64), state("y", 64)];
        let info = ProgramInfo::build(&items);
        let mut accel = std::collections::HashMap::new();
        accel.insert("gemv".to_string(), kernel_entry(&["a", "x"], &["y"]));
        let verdict = analyze_resident_safety(&items, &accel, &info, &universe);
        assert!(verdict.resident_ok, "kernel-only program goes resident");
        assert!(verdict.blocker.is_none());
    }

    /// Host access is checked against the union of eligible kernel buffers.
    #[test]
    fn multiple_kernels_union_arrays_block_host_access() {
        let universe = crate::type_universe::TypeUniverse::new();
        let info = build_info(&[("a", 4096), ("b", 4096), ("x", 64), ("y", 64)]);
        let mut accel = std::collections::HashMap::new();
        accel.insert("first".to_string(), kernel_entry(&["a", "x"], &["y"]));
        accel.insert("second".to_string(), kernel_entry(&["b"], &["y"]));
        let items = [make_defn("peek", &["b"])];
        let verdict = analyze_resident_safety(&items, &accel, &info, &universe);
        assert!(!verdict.resident_ok, "second kernel's array must block");
        assert_eq!(verdict.blocker.as_ref().map(|(f, _)| f.as_str()), Some("b"));
    }

    /// Multiple kernels do not reject residency when host code only touches
    /// fields outside their buffer union.
    #[test]
    fn multi_kernel_unrelated_host_access_keeps_resident_ok() {
        let universe = crate::type_universe::TypeUniverse::new();
        let info = build_info(&[("a", 4096), ("b", 4096), ("other", 4096), ("y", 64)]);
        let accel = std::collections::HashMap::from([
            ("first".into(), kernel_entry(&["a"], &["y"])),
            ("second".into(), kernel_entry(&["b"], &["y"])),
        ]);
        let items = [make_defn("peek", &["other"])];
        let (verdict, inventory) =
            analyze_resident_safety_with_inventory(&items, &accel, &info, &universe, true);
        assert!(verdict.resident_ok);
        assert!(verdict.blocker.is_none());
        assert!(inventory.is_empty());
    }

    /// Per-field inventory records every kernel-touched array blocked by
    /// host code while `blocker` keeps the first host access.
    #[test]
    fn multi_kernel_blocker_inventory_is_per_field_and_preserves_first() {
        let universe = crate::type_universe::TypeUniverse::new();
        let info = build_info(&[("a", 4096), ("b", 4096), ("other", 4096), ("y", 64)]);
        let accel = std::collections::HashMap::from([
            ("first".into(), kernel_entry(&["a"], &["y"])),
            ("second".into(), kernel_entry(&["b"], &["y"])),
        ]);
        let items = [
            make_defn("peek_a", &["a"]),
            make_defn("peek_b", &["b"]),
            make_defn("peek_other", &["other"]),
        ];
        let (verdict, inventory) =
            analyze_resident_safety_with_inventory(&items, &accel, &info, &universe, true);
        assert!(!verdict.resident_ok);
        assert_eq!(
            verdict
                .blocker
                .as_ref()
                .map(|(f, ctx)| (f.as_str(), ctx.as_str())),
            Some(("a", "defn peek_a"))
        );
        assert_eq!(inventory.len(), 2);
        assert_eq!(inventory.get("a").map(String::as_str), Some("defn peek_a"));
        assert_eq!(inventory.get("b").map(String::as_str), Some("defn peek_b"));
        assert!(!inventory.contains_key("other"));
    }

    /// Diagnostic inventory is sorted by field, retains the first host access
    /// per field, and diagnostic-off returns an empty inventory with the same
    /// verdict and first blocker.
    #[test]
    fn multi_kernel_inventory_sorted_first_retained_and_diagnostic_toggle() {
        let universe = crate::type_universe::TypeUniverse::new();
        let info = build_info(&[("a", 4096), ("b", 4096), ("y", 64)]);
        let accel = std::collections::HashMap::from([
            ("writer".into(), kernel_entry(&["y"], &["b"])),
            ("reader".into(), kernel_entry(&["a"], &["y"])),
        ]);
        let items = [
            make_defn("peek_b_first", &["b"]),
            make_defn("peek_a_first", &["a"]),
            make_defn("peek_b_second", &["b"]),
            make_defn("peek_a_second", &["a"]),
        ];
        let (on_verdict, inventory) =
            analyze_resident_safety_with_inventory(&items, &accel, &info, &universe, true);
        let (off_verdict, off_inventory) =
            analyze_resident_safety_with_inventory(&items, &accel, &info, &universe, false);

        assert!(!on_verdict.resident_ok);
        assert_eq!(
            on_verdict
                .blocker
                .as_ref()
                .map(|(f, ctx)| (f.as_str(), ctx.as_str())),
            Some(("b", "defn peek_b_first"))
        );
        let fields: Vec<&str> = inventory.keys().map(String::as_str).collect();
        assert_eq!(fields, vec!["a", "b"]);
        assert_eq!(
            inventory.get("a").map(String::as_str),
            Some("defn peek_a_first")
        );
        assert_eq!(
            inventory.get("b").map(String::as_str),
            Some("defn peek_b_first")
        );
        assert!(off_inventory.is_empty());
        assert_eq!(off_verdict.resident_ok, on_verdict.resident_ok);
        assert_eq!(off_verdict.blocker, on_verdict.blocker);
    }

    #[test]
    fn host_mutation_of_second_kernel_input_vetoes_residency() {
        let universe = crate::type_universe::TypeUniverse::new();
        let info = build_info(&[("a", 4096), ("b", 4096), ("y", 64)]);
        let accel = std::collections::HashMap::from([
            ("first".into(), kernel_entry(&["a"], &["y"])),
            ("second".into(), kernel_entry(&["b"], &["y"])),
        ]);
        // The current syntactic scan cannot prove a zero-trip loop dead.
        for zero in [true, false] {
            let items = [make_mutation_defn("poke", "b", zero)];
            let verdict = analyze_resident_safety(&items, &accel, &info, &universe);
            assert!(!verdict.resident_ok);
            assert_eq!(verdict.blocker.as_ref().map(|(f, _)| f.as_str()), Some("b"));
        }
    }

    /// No eligible kernel means fallback/full-copy even
    /// without a host-side blocker.
    #[test]
    fn no_eligible_kernel_is_not_resident() {
        let universe = crate::type_universe::TypeUniverse::new();
        let info = build_info(&[("a", 4096), ("b", 4096)]);
        let mut fallback = kernel_entry(&["a"], &["b"]);
        fallback.shape.eligible = false;
        let accel = std::collections::HashMap::from([("compute".into(), fallback)]);
        let items = [make_defn("peek", &["a"])];
        let verdict = analyze_resident_safety(&items, &accel, &info, &universe);
        assert!(
            !verdict.resident_ok,
            "no eligible kernel cannot go resident"
        );
        assert!(verdict.blocker.is_none());
    }

    #[test]
    fn resident_version_invalidated_by_host_update_to_kernel_output() {
        let universe = crate::type_universe::TypeUniverse::new();
        let info = build_info(&[("a", 4096), ("y", 64)]);
        let accel =
            std::collections::HashMap::from([("compute".into(), kernel_entry(&["a"], &["y"]))]);

        let resident = analyze_resident_safety(&[], &accel, &info, &universe);
        assert!(
            resident.resident_ok,
            "kernel-only baseline must remain resident"
        );

        let items = [make_mutation_defn("host_update_y", "y", false)];
        let verdict = analyze_resident_safety(&items, &accel, &info, &universe);
        assert!(
            !verdict.resident_ok,
            "a host update to a kernel-written array must invalidate resident execution"
        );
        assert_eq!(
            verdict.blocker,
            Some(("y".to_string(), "defn host_update_y".to_string())),
            "the invalidating host update must be attributed to the field and defn"
        );
    }

    #[test]
    fn stale_host_read_after_kernel_write_blocks_residency() {
        let universe = crate::type_universe::TypeUniverse::new();
        let info = build_info(&[("a", 4096), ("y", 64)]);
        let accel =
            std::collections::HashMap::from([("compute".into(), kernel_entry(&["a"], &["y"]))]);
        let items = [make_defn("read_back_y", &["y"])];
        let verdict = analyze_resident_safety(&items, &accel, &info, &universe);
        assert!(
            !verdict.resident_ok,
            "a host read of kernel-written state must not rely on stale staging data"
        );
        assert_eq!(
            verdict.blocker,
            Some(("y".to_string(), "defn read_back_y".to_string())),
            "the stale host read must be attributed to the output field and defn"
        );
    }

    #[test]
    fn host_update_to_kernel_input_blocks_residency() {
        let universe = crate::type_universe::TypeUniverse::new();
        let info = build_info(&[("x", 64), ("y", 64)]);
        let accel =
            std::collections::HashMap::from([("compute".into(), kernel_entry(&["x"], &["y"]))]);
        let items = [make_mutation_defn("host_update_x", "x", false)];
        let verdict = analyze_resident_safety(&items, &accel, &info, &universe);
        assert!(
            !verdict.resident_ok,
            "a host update of a kernel-read array must block resident execution"
        );
        assert_eq!(
            verdict.blocker,
            Some(("x".to_string(), "defn host_update_x".to_string())),
            "the host input update must be attributed to the field and defn"
        );
    }
}

/// 2026-09-18 (M3.5, moved from the SPIR-V router so frontend analyses and
/// backend routers share one source of truth): a cooperative row kernel
/// maps its LANES independently of the work-item counter — the counter is
/// the row, the lanes are positions inside it. Coalescing and lane-mapping
/// analyses must treat the two dimensions separately.
pub fn is_cooperative_shape(shape: &KernelShape) -> bool {
    // 2026-10-03 (M3, plan `2026-10-03-m3-row-form-lowering.md`): the knob
    // conjunct RETIRED — the row form is the general lowering's own
    // decision now (the cooperative emitters retired with it; the A/B
    // verdicts in `benchmarks/results/2026-10-03-emitter-retirement-ab.md`
    // measured the gap this lowering closes). The gate = the declaration
    // (the kind-matched composites) + the fact + the flat counter: the
    // reduction fact stays for the general machinery's proofs; the
    // specialization is declared.
    shape.reduction.is_some()
        && (match shape.reduction.as_ref().map(|r| &r.kind) {
            Some(ReductionKind::Softmax) => {
                crate::analysis::gemm_shape::declared_composite(shape, "softmax_rows")
            }
            _ => {
                crate::analysis::gemm_shape::declared_matmul(shape)
                    || crate::analysis::gemm_shape::declared_composite(shape, "dot")
            }
        })
        && !kernel_stmts_decompose_counter(shape)
}

/// True when any kernel statement derives a value from the counter via
/// division or modulo (the flattened-2D signature: `m = i / N`, `n = i % N`).
pub fn kernel_stmts_decompose_counter(shape: &KernelShape) -> bool {
    fn expr_decomposes(e: &Expr, iv: &str) -> bool {
        match e {
            Expr::BinaryOp(kind, l, r) => {
                let here = matches!(
                    kind,
                    crate::ast::BinaryOpKind::Div | crate::ast::BinaryOpKind::Mod
                ) && matches!(l.as_ref(), Expr::Identifier(n) if n == iv);
                here || expr_decomposes(l, iv) || expr_decomposes(r, iv)
            }
            Expr::Call(_, args, _) => args.iter().any(|a| expr_decomposes(a, iv)),
            _ => false,
        }
    }
    fn stmt_decomposes(s: &Statement, iv: &str) -> bool {
        match s {
            Statement::Assign(_, rhs) => expr_decomposes(rhs, iv),
            Statement::Let { expr: Some(e), .. } => expr_decomposes(e, iv),
            Statement::Foreach { list, body, .. } => {
                expr_decomposes(list, iv) || body.iter().any(|b| stmt_decomposes(b, iv))
            }
            _ => false,
        }
    }
    shape
        .kernel_stmts
        .iter()
        .any(|s| stmt_decomposes(s, &shape.index_var))
}

#[cfg(test)]
mod fold_idiom_tests {
    //! 2026-11-06 (§12 W3/W3.1): the hand-written fold idioms — detection
    //! per kind, the near-miss classes, and the gate-3 numeric license.

    use super::*;
    use crate::ast::{BinaryOpKind, Dimension, TopLevel, Type};

    fn range(end: i64) -> Expr {
        Expr::Range {
            start: Box::new(Expr::Decimal(0)),
            end: Box::new(Expr::Decimal(end)),
            inclusive: false,
        }
    }

    fn idx(buf: &str, e: Expr) -> Expr {
        Expr::Index(Box::new(Expr::Identifier(buf.into())), Box::new(e))
    }

    /// The fold rhs per kind (non-commuted): `acc ⊕ a[k]` / `Max#(acc, a[k])`.
    fn fold_rhs(kind: ReductionKind) -> Expr {
        let operand = idx("a", Expr::Identifier("k".into()));
        let acc = Expr::Identifier("acc".into());
        match kind {
            ReductionKind::Sum => {
                Expr::BinaryOp(BinaryOpKind::Add, Box::new(acc), Box::new(operand))
            }
            ReductionKind::Product => {
                Expr::BinaryOp(BinaryOpKind::Mul, Box::new(acc), Box::new(operand))
            }
            ReductionKind::Min => Expr::Call("Min#".into(), vec![acc, operand], None),
            ReductionKind::Max => Expr::Call("Max#".into(), vec![acc, operand], None),
            _ => unreachable!("test kinds only"),
        }
    }

    fn fold_stmts(kind: ReductionKind, commuted: bool) -> Vec<Statement> {
        let operand = idx("a", Expr::Identifier("k".into()));
        let acc = Expr::Identifier("acc".into());
        let rhs = match kind {
            ReductionKind::Sum => Expr::BinaryOp(
                BinaryOpKind::Add,
                Box::new(acc.clone()),
                Box::new(operand.clone()),
            ),
            ReductionKind::Product => Expr::BinaryOp(
                BinaryOpKind::Mul,
                Box::new(acc.clone()),
                Box::new(operand.clone()),
            ),
            ReductionKind::Min => Expr::Call("Min#".into(), vec![acc.clone(), operand], None),
            ReductionKind::Max => Expr::Call("Max#".into(), vec![acc.clone(), operand], None),
            _ => unreachable!("test kinds only"),
        };
        let rhs = if commuted {
            match kind {
                ReductionKind::Sum | ReductionKind::Product => match &rhs {
                    // x ⊕ acc — the operand and acc swap sides.
                    Expr::BinaryOp(op, l, rr) => Expr::BinaryOp(*op, rr.clone(), l.clone()),
                    _ => rhs,
                },
                ReductionKind::Min | ReductionKind::Max => match &rhs {
                    Expr::Call(name, args, ext) => Expr::Call(
                        name.clone(),
                        vec![args[1].clone(), args[0].clone()],
                        ext.clone(),
                    ),
                    _ => rhs,
                },
                _ => rhs,
            }
        } else {
            rhs
        };
        vec![Statement::Foreach {
            item: "k".into(),
            list: Box::new(range(1024)),
            body: vec![Statement::Assign(Expr::Identifier("acc".into()), rhs)],
            modifiers: vec![],
        }]
    }

    fn near_miss_stmts(
        two_stmts: bool,
        operand_non_index: bool,
        idx_reads_acc: bool,
    ) -> Vec<Statement> {
        let operand = if operand_non_index {
            Expr::BinaryOp(
                BinaryOpKind::Add,
                Box::new(Expr::Identifier("a".into())),
                Box::new(Expr::Decimal(1)),
            )
        } else if idx_reads_acc {
            idx("a", Expr::Identifier("acc".into()))
        } else {
            idx("a", Expr::Identifier("k".into()))
        };
        let rhs = Expr::BinaryOp(
            BinaryOpKind::Add,
            Box::new(Expr::Identifier("acc".into())),
            Box::new(operand),
        );
        let mut body = vec![Statement::Assign(Expr::Identifier("acc".into()), rhs)];
        if two_stmts {
            body.push(Statement::Assign(
                Expr::Identifier("acc".into()),
                Expr::Decimal(0),
            ));
        }
        vec![Statement::Foreach {
            item: "k".into(),
            list: Box::new(range(1024)),
            body,
            modifiers: vec![],
        }]
    }

    fn int_buffer_items(elem: Type) -> Vec<TopLevel> {
        vec![TopLevel::Statement(Box::new(Statement::Let {
            name: "a".into(),
            names: vec![],
            ty: Some(Type::Vector(
                Box::new(elem),
                vec![Dimension::Anonymous(4096)],
            )),
            expr: None,
            modifiers: vec![],
        }))]
    }

    fn fold_shape(kind: ReductionKind, inner: Expr) -> KernelShape {
        fold_shape_flags(kind, inner, false, false)
    }

    fn fold_shape_flags(
        kind: ReductionKind,
        inner: Expr,
        approx_declared: bool,
        exact_declared: bool,
    ) -> KernelShape {
        KernelShape {
            index_var: "i".into(),
            count_expr: Some(Expr::Decimal(64)),
            kernel_stmts: vec![],
            host_stmts: vec![],
            read_buffers: vec!["a".into()],
            write_buffers: vec!["y".into()],
            scalar_ins: vec![],
            eligible: true,
            reasons: vec![],
            work_cols: None,
            reduction: Some(ReductionInfo {
                inner,
                kind,
                row_buf: "a".into(),
                col_buf: String::new(),
                out_buf: "y".into(),
                seq: false,
                foreach_approx: false,
                foreach_exact: false,
                foreach_parallel: false,
            }),
            deferred_normalize: None,
            idiom_lane: false,
            approx_declared,
            exact_declared,
        }
    }

    const FOLD_KINDS: [ReductionKind; 4] = [
        ReductionKind::Sum,
        ReductionKind::Product,
        ReductionKind::Min,
        ReductionKind::Max,
    ];

    #[test]
    fn idiom_detected_per_kind_both_orders() {
        for kind in FOLD_KINDS {
            for commuted in [false, true] {
                let red = detect_idiom_fold(&fold_stmts(kind, commuted), "i")
                    .unwrap_or_else(|| panic!("{kind:?} commuted={commuted} must detect"));
                assert_eq!(red.kind, kind);
                assert_eq!(red.row_buf, "a");
            }
        }
    }

    #[test]
    fn idiom_near_misses_fall_through() {
        // Multi-statement body: not a single fold (W4 names this).
        assert!(detect_idiom_fold(&near_miss_stmts(true, false, false), "i").is_none());
        // Operand is not a plain buffer read.
        assert!(detect_idiom_fold(&near_miss_stmts(false, true, false), "i").is_none());
        // The index reads the accumulator — a scan shape, not a fold.
        assert!(detect_idiom_fold(&near_miss_stmts(false, false, true), "i").is_none());
    }

    #[test]
    fn idiom_lane_license_gate3() {
        let items = int_buffer_items(Type::int());
        for kind in FOLD_KINDS {
            let shape = fold_shape(kind, Expr::Decimal(1024));
            assert!(
                fold_idiom_lane(&shape, &items),
                "{kind:?} int fold must license"
            );
            let items_f = int_buffer_items(Type::float());
            assert!(
                !fold_idiom_lane(&shape, &items_f),
                "{kind:?} float fold must not license"
            );
            let shape_k = fold_shape(kind, Expr::Decimal(1000));
            assert!(
                !fold_idiom_lane(&shape_k, &items),
                "{kind:?} non-32-multiple must refuse"
            );
            let shape_n = fold_shape(kind, Expr::Identifier("N".into()));
            assert!(
                !fold_idiom_lane(&shape_n, &items),
                "{kind:?} non-const must refuse"
            );
        }
    }

    #[test]
    fn float_approx_licenses_the_lane() {
        // 2026-11-08 (P1): `approx` is the float-reassociation license.
        let items_f = int_buffer_items(Type::float());
        for kind in FOLD_KINDS {
            let shape = fold_shape_flags(kind, Expr::Decimal(1024), true, false);
            assert!(
                fold_idiom_lane(&shape, &items_f),
                "{kind:?} approx float must license"
            );
            assert_eq!(fold_idiom_outcome(&shape, &items_f), Ok(()));
        }
    }

    #[test]
    fn float_exact_pins_sequential() {
        // 2026-11-08 (P1): `exact` asserts the precise sequential result.
        let items_f = int_buffer_items(Type::float());
        for kind in FOLD_KINDS {
            let shape = fold_shape_flags(kind, Expr::Decimal(1024), false, true);
            assert!(
                !fold_idiom_lane(&shape, &items_f),
                "{kind:?} exact float must not reassociate"
            );
            assert_eq!(
                fold_idiom_outcome(&shape, &items_f),
                Err(FoldIdiomBlock::ExactPinned)
            );
        }
        // Int folds are exact in any order — `exact` does not block them.
        let items_i = int_buffer_items(Type::int());
        for kind in FOLD_KINDS {
            let shape = fold_shape_flags(kind, Expr::Decimal(1024), false, true);
            assert!(
                fold_idiom_lane(&shape, &items_i),
                "{kind:?} exact int stays licensed"
            );
        }
    }

    #[test]
    fn per_foreach_numeric_pair_overrides_the_node() {
        // 2026-11-08 precedence: seq > foreach exact > foreach approx >
        // node exact > node approx > precise default.
        let items_f = int_buffer_items(Type::float());
        // foreach `approx` overrides a node-level `exact`.
        let mut shape = fold_shape_flags(ReductionKind::Sum, Expr::Decimal(1024), false, true);
        shape.reduction.as_mut().unwrap().foreach_approx = true;
        assert!(fold_idiom_lane(&shape, &items_f));
        // foreach `exact` overrides a node-level `approx`.
        let mut shape = fold_shape_flags(ReductionKind::Sum, Expr::Decimal(1024), true, false);
        shape.reduction.as_mut().unwrap().foreach_exact = true;
        assert_eq!(
            fold_idiom_outcome(&shape, &items_f),
            Err(FoldIdiomBlock::ExactPinned)
        );
        // `seq` still wins over a per-fold `approx`.
        let mut shape = fold_shape_flags(ReductionKind::Sum, Expr::Decimal(1024), false, false);
        {
            let red = shape.reduction.as_mut().unwrap();
            red.foreach_approx = true;
            red.seq = true;
        }
        assert_eq!(
            fold_idiom_outcome(&shape, &items_f),
            Err(FoldIdiomBlock::SeqPinned)
        );
    }

    fn seq_foreach_stmts() -> Vec<Statement> {
        vec![Statement::Foreach {
            item: "k".into(),
            list: Box::new(range(8)),
            body: vec![],
            modifiers: vec![crate::ast::Annotation {
                name: "seq".to_string(),
                value: None,
            }],
        }]
    }

    #[test]
    fn seq_redundancy_reports_only_provable_cases() {
        use super::seq_redundancy;
        // Integer fold: order-independent → redundant.
        let items_i = int_buffer_items(Type::int());
        let mut shape = fold_shape(ReductionKind::Sum, Expr::Decimal(1024));
        shape.kernel_stmts = seq_foreach_stmts();
        let reason = seq_redundancy(&shape, &items_i).expect("int fold seq is redundant");
        assert!(reason.contains("integer folds"), "{reason}");
        // Float fold: rounding makes the order observable → never redundant.
        let items_f = int_buffer_items(Type::float());
        let mut shape = fold_shape(ReductionKind::Sum, Expr::Decimal(1024));
        shape.kernel_stmts = seq_foreach_stmts();
        assert!(seq_redundancy(&shape, &items_f).is_none());
        // Eligible effect-free disjoint map: order unobservable → redundant.
        let mut map = fold_shape(ReductionKind::Sum, Expr::Decimal(1024));
        map.reduction = None;
        map.kernel_stmts = seq_foreach_stmts();
        map.eligible = true;
        let reason = seq_redundancy(&map, &items_i).expect("map seq is redundant");
        assert!(reason.contains("independent"), "{reason}");
        // Ineligible body: cannot prove → no warning.
        map.eligible = false;
        assert!(seq_redundancy(&map, &items_i).is_none());
        // No seq: nothing to say.
        let mut plain = fold_shape(ReductionKind::Sum, Expr::Decimal(1024));
        plain.kernel_stmts = vec![];
        assert!(seq_redundancy(&plain, &items_i).is_none());
    }

    #[test]
    fn seq_foreach_pins_the_float_fold_lane() {
        // 2026-11-08 (seq-loop decision): `seq` on the fold's foreach makes
        // the iteration order observable — float accumulation must not be
        // reassociated. Integer folds are order-independent (seq redundant).
        let items_f = int_buffer_items(Type::float());
        for kind in FOLD_KINDS {
            let mut shape = fold_shape_flags(kind, Expr::Decimal(1024), true, false);
            shape.reduction.as_mut().unwrap().seq = true;
            assert!(
                !fold_idiom_lane(&shape, &items_f),
                "{kind:?}: seq float fold must not reassociate"
            );
            assert_eq!(
                fold_idiom_outcome(&shape, &items_f),
                Err(FoldIdiomBlock::SeqPinned)
            );
        }
        let items_i = int_buffer_items(Type::int());
        for kind in FOLD_KINDS {
            let mut shape = fold_shape_flags(kind, Expr::Decimal(1024), false, false);
            shape.reduction.as_mut().unwrap().seq = true;
            assert!(
                fold_idiom_lane(&shape, &items_i),
                "{kind:?}: seq is redundant for integer folds"
            );
        }
    }

    #[test]
    fn idiom_near_miss_diagnosis_names_the_fact() {
        use super::diagnose_idiom_fold;
        // Multi-statement fold body.
        let reason = diagnose_idiom_fold(&near_miss_stmts(true, false, false)).expect("near-miss");
        assert!(reason.contains("single statement"), "{reason}");
        // Operand is not a plain buffer read.
        let reason = diagnose_idiom_fold(&near_miss_stmts(false, true, false)).expect("near-miss");
        assert!(reason.contains("plain buffer read"), "{reason}");
        // Index reads the accumulator (a scan, not a fold).
        let reason = diagnose_idiom_fold(&near_miss_stmts(false, false, true)).expect("near-miss");
        assert!(reason.contains("scan"), "{reason}");
        // Unsupported fold operator.
        let unsupported = vec![Statement::Foreach {
            item: "k".into(),
            list: Box::new(range(8)),
            body: vec![Statement::Assign(
                Expr::Identifier("acc".into()),
                Expr::Call(
                    "Fma#".into(),
                    vec![
                        Expr::Identifier("acc".into()),
                        idx("a", Expr::Identifier("k".into())),
                    ],
                    None,
                ),
            )],
            modifiers: vec![],
        }];
        let reason = diagnose_idiom_fold(&unsupported).expect("near-miss");
        assert!(reason.contains("only `+`"), "{reason}");
        // Not fold-shaped at all — no near-miss claim (a map body).
        let map = vec![Statement::Foreach {
            item: "k".into(),
            list: Box::new(range(8)),
            body: vec![Statement::Assign(
                Expr::Identifier("y".into()),
                Expr::BinaryOp(
                    crate::ast::BinaryOpKind::Add,
                    Box::new(Expr::Identifier("x".into())),
                    Box::new(Expr::Decimal(1)),
                ),
            )],
            modifiers: vec![],
        }];
        assert!(diagnose_idiom_fold(&map).is_none());
    }

    #[test]
    fn idiom_why_not_names_the_blocking_gate() {
        let items = int_buffer_items(Type::int());
        let ok = fold_shape(ReductionKind::Sum, Expr::Decimal(1024));
        assert_eq!(fold_idiom_outcome(&ok, &items), Ok(()));
        let non_const = fold_shape(ReductionKind::Sum, Expr::Identifier("N".into()));
        assert_eq!(
            fold_idiom_outcome(&non_const, &items),
            Err(FoldIdiomBlock::LengthNotConst)
        );
        let not32 = fold_shape(ReductionKind::Sum, Expr::Decimal(1000));
        assert_eq!(
            fold_idiom_outcome(&not32, &items),
            Err(FoldIdiomBlock::LengthNotMultiple32)
        );
        let float_items = int_buffer_items(Type::float());
        assert_eq!(
            fold_idiom_outcome(&ok, &float_items),
            Err(FoldIdiomBlock::FloatUnlicensed)
        );
        let no_fold = fold_shape(ReductionKind::Sum, Expr::Decimal(1024));
        assert_eq!(
            fold_idiom_outcome(
                &KernelShape {
                    reduction: None,
                    ..no_fold.clone()
                },
                &items
            ),
            Err(FoldIdiomBlock::NoFold)
        );
        // Every blocking fact has a non-empty, actionable message.
        for b in [
            FoldIdiomBlock::NoFold,
            FoldIdiomBlock::CounterDecomposed,
            FoldIdiomBlock::LengthNotConst,
            FoldIdiomBlock::LengthNotMultiple32,
            FoldIdiomBlock::FloatUnlicensed,
        ] {
            assert!(!b.describe().is_empty());
        }
    }

    /// 2026-12-17 (parallel-foreach): a `parallel` fold is an implicit
    /// `approx` licence and suppresses the seq pin. Int folds were already
    /// order-independent; parallel must keep both kinds licensed.
    #[test]
    fn parallel_licenses_the_float_fold_lane() {
        for kind in FOLD_KINDS {
            let mut shape = fold_shape_flags(kind, Expr::Decimal(1024), false, false);
            shape.reduction.as_mut().unwrap().foreach_parallel = true;
            assert!(
                fold_idiom_lane(&shape, &int_buffer_items(Type::float())),
                "{kind:?}: parallel float fold must license reassociation"
            );
            assert!(fold_idiom_lane(&shape, &int_buffer_items(Type::int())));
        }
    }

    #[test]
    fn parallel_suppresses_the_seq_pin() {
        for kind in FOLD_KINDS {
            let mut shape = fold_shape_flags(kind, Expr::Decimal(1024), false, false);
            {
                let red = shape.reduction.as_mut().unwrap();
                red.foreach_parallel = true;
                red.seq = true;
            }
            assert!(
                fold_idiom_lane(&shape, &int_buffer_items(Type::float())),
                "{kind:?}: parallel must suppress the seq pin"
            );
        }
    }
}
