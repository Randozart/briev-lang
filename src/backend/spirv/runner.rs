//! `.abv` standalone runtime generation (2026-08-31, plan
//! abv-gpu-by-default item 4): an Accelerator Briev Volume is PURE GPU code
//! — the compile emits one `.spv` per kernel PLUS a self-contained C runner
//! that drives them.
//!
//! The runner IS the .abv node graph: state = the kernel SSBO projection,
//! each eligible node = a kernel dispatched resident-mode, each scalar-only
//! node = a host-side body (the phase machine), the loop = declared node
//! order until convergence (a full pass fires nothing).
//!
//! v1 surface (everything else is a helpful gen-time error naming the fix):
//! - pre-conditions over scalar state + literals (`i < nb`, `phase == 1`)
//! - `BeginProgram` markers → true (the counter fast-forward terminates the
//!   node: after the pass, the host sets `i = N` so the pre goes false)
//! - scalar-only bodies for non-kernel nodes (assignments + term)
//! - `get_env_int!("K")` initializers, literal initializers
//! - constant-indexed array reads in conditions/prints (observables)
//!
//! Undo: delete this module and its call sites in compile.rs / main.rs.

use crate::analysis::accel::AccelDecision;
use crate::analysis::accel::AccelEntry;
use crate::ast::{BinaryOpKind, Expr, Statement, TopLevel, Transaction, Type, UnaryOpKind};
use crate::backend::gpu_lowering::GpuLowering;
use crate::backend::spirv::SpirvBuilder;
use crate::backend::spirv::gemm;
use crate::backend::spirv::lower::collect_state_fields;
use crate::type_universe::TypeUniverse;
use std::collections::HashMap;

/// One SSBO member: name, HOST byte offset (packed — the runner `state[]`
/// layout and the S_ macros), DEVICE projection byte offset (the shared
/// rule in `FnLowerer::projection_offsets` — vec4-eligible arrays are
/// 16B-aligned), element size, element count, and whether it is an array.
#[derive(Debug, Clone)]
pub struct RunnerField {
    pub name: String,
    pub offset: u64,
    pub proj_offset: u64,
    pub elem_bytes: u32,
    pub count: u64,
    pub is_array: bool,
    pub type_is_float: bool,
}

/// A kernel the runner dispatches: node name, embedded SPIR-V, the index
/// variable to fast-forward, and the work-item count expression.
/// 2026-10-01 (contract (B) increment, plan
/// `2026-09-30-kernel-plan-and-per-target-lowering.md` §7/§12): how the
/// runner launches one kernel. S1's `split: u32` field (2026-09-30,
/// `7d3441d0`) carried the partial's factor BESIDE the geometry flags —
/// one fact, two homes. The geometry is the single carrier: contract (B)
/// narrows `KernelBlob` to `{name, domain, bytes, geometry}`, and this
/// enum is that slot (the runner kernel remains the honest currency
/// until the narrowing lands). Undo: fold the variants back into fields.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DispatchGeometry {
    /// Launch `n` items; the kernel's flags (fused_mma / ptx_tensor /
    /// block-per-workitem / coop) pick the arm inside
    /// `dispatch_geometry_stmt`. Every ship kernel, and a split node's
    /// `__combine` companion.
    Plain,
    /// Split partial: flat launch of `n * factor` work items (one CTA
    /// per `(work_item, slice)`), then the companion takes `Plain` —
    /// two ordered launches of one logical node.
    Split { factor: u32 },
}

pub struct RunnerKernel {
    pub name: String,
    pub spirv: Vec<u8>,
    /// 2026-11-08 (Stage F): OpenCL-flavored SPIR-V image (Level Zero/NEO).
    /// Empty = no OpenCL image; those drivers fall through to `spirv`.
    pub opencl_spirv: Vec<u8>,
    /// 2026-09-02 (plan 2026-09-02-image-and-dehashtag, revised): this
    /// kernel's image storage plans — the SSBO field table and the runtime
    /// (step 4: VkImage bindings + download) key off these.
    pub image_plans: Vec<crate::analysis::image_storage::ImageStoragePlan>,
    pub index_var: String,
    pub count_expr: Expr,
    /// 2D dispatch width (None = 1D). Mirrors `KernelShape::work_cols` —
    /// the runner must dispatch the SAME geometry the blob was built for.
    pub work_cols: Option<u64>,
    /// Cooperative row kernel (plan 2026-09-01-cooperative-row-kernels):
    /// dispatch nx = 32 lanes x ny = rows.
    pub cooperative: bool,
    /// 2026-09-10 (cp.async stages): dynamic shared-memory bytes the CUDA
    /// runtime must opt in to at launch (cuFuncSetAttribute + the launch's
    /// sharedMemBytes). 0 = none (every non-staged kernel).
    pub shared_bytes: u32,
    /// Tiled GEMM (plan 2026-09-01-m2-gemm M2.1): the blob is a shared-
    /// memory tiled kernel (LocalSize 16x16, 64x64 tile). Dispatch is 1D
    /// flattened: workgroups = (M/64)*(N/64), nx items = workgroups * 16
    /// (the driver divides by the module's local_x = 16).
    pub tiled: bool,
    /// Tensor GEMM (plan 2026-09-01-m2-tensor-cores): cooperative-matrix
    /// kernel (LocalSize 32, 16x16 tile). Dispatch: workgroups = (M/16)*
    /// (N/16) = n/256, nx items = workgroups * 32.
    pub tensor: bool,
    /// 2026-09-02 (B-reuse rung): the EFFECTIVE tile-rows the tensor blob
    /// was built with — `GemmPlan::coopmat_tile_rows(plan.m)` — so the
    /// runner's dispatch formula and the kernel's grid decode can never
    /// disagree (a mismatch = out-of-range tiles = garbage output).
    pub tensor_tile_rows: u32,
    /// PTX tensor warp-tile kernel (plan 2026-09-08-ptx-tier-execution
    /// S3b): one 32×16 C tile per 32-lane block, decoded from ctaid.y.
    /// The count expr is the WORK count (M*N, the counter fast-forward);
    /// the dispatch launches ny = count/(32*16) blocks.
    pub ptx_tensor: bool,
    /// 2026-09-15 (Phase 4b mma rung): the ONE fused attention kernel
    /// (f16 mma, m_tile = 16 rows per 32-lane block). The count expr carries
    /// the WORK count (M·N, for the counter fast-forward); the dispatch
    /// launches ny = count / fused_mma_blocks_div blocks.
    pub fused_mma: bool,
    /// For `fused_mma`: count / this = the block count (16 × on for the
    /// full-width row-tile kernel).
    pub fused_mma_blocks_div: u32,
    /// 2026-09-09 (S3b+ perf rungs): CUDA block thread count for this
    /// kernel (default 64 — the driver's fixed block size). The S3b+
    /// multi-warp tensor kernels launch mw*nw*32-thread blocks; the
    /// dispatch geometry and the runtime's launch both key off this.
    pub block_threads: u32,
    /// 2026-09-15 (Phase 3 enablement): this kernel's TOUCHED state fields
    /// (read_buffers ∪ write_buffers ∪ scalar_ins ∪ {index_var}) — the
    /// per-kernel `BrievField` table and the SSBO surface. No kernel packs
    /// a field it does not touch, so aliased slots are never clobbered by a
    /// foreign field's upload.
    pub touched_fields: Vec<String>,
    /// 2026-09-17 (CyberLlama plan M2.0): optional PTX/CUBIN image for the
    /// CUDA lane — `briev_dev_cuda` feeds it to cuModuleLoadData (entry
    /// sentinel "main"). Empty = no CUDA image; the runtime's per-driver
    /// blob selection then falls back per kernel (CPU lane for it). The
    /// `.spirv` field keeps serving the Vulkan/OpenCL lanes; `build_ptx_
    /// kernels` blobs are merged in by the compile pipeline (compile.rs).
    pub ptx: Vec<u8>,
    /// Projected scalar loads proven by the CUDA emitter. An empty list
    /// proves no loads. None retains the conservative touched-field set.
    pub cuda_scalar_reads: Option<Vec<String>>,
    /// 2026-09-18 (P1 lane-coverage fix): each block IS one work item.
    /// The lane-mapped reduction needs all32 lanes of each warp alive for
    /// full d-coverage; the grid must be `count` blocks (not
    /// `ceil(count/block_threads)`). The dispatch multiplies the launch
    /// count by `block_threads` so the driver's `gx = ceil(n*bx/bx) = n`.
    /// False for every non-lane-reduction kernel (zero-fill contract).
    pub block_per_workitem: bool,
    /// 2026-10-01 (contract (B) increment, plan
    /// `2026-09-30-kernel-plan-and-per-target-lowering.md` §7/§12): the
    /// launch geometry — contract (B)'s `{name, domain, bytes, geometry}`
    /// slot carried on today's honest currency (the full RunnerKernel).
    /// Absorbs S1's bare `split: u32` (2026-09-30): the split knowledge
    /// lives HERE, beside the launch shape, not as a field apart from it.
    pub geometry: DispatchGeometry,
    /// 2026-09-30 (per-lane projections, plan
    /// 2026-09-30-kernel-plan-and-per-target-lowering.md Phase 2): the node
    /// this kernel dispatches for. Equals `name` for a primary kernel; a
    /// companion (e.g. a split combine) carries the primary node's name so
    /// the runner groups it. Enables per-lane kernel *sets* (item (B)) —
    /// different kernel counts on CUDA vs Vulkan for one node.
    pub owner: String,
    /// Which lane(s) may launch this kernel.
    pub domain: KernelDomain,
}

/// 2026-09-30 (Phase 2): the lane(s) a kernel belongs to. `Shared` is the
/// ship case (a dual-image desc selected per driver); `CudaOnly` /
/// `VulkanOnly` are per-lane projections (a companion or a lane-specific
/// variant).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KernelDomain {
    Shared,
    CudaOnly,
    VulkanOnly,
}

/// The SSBO layout EXACTLY as the kernel sees it (name-sorted, real element
/// widths) — derived with the same builder helpers the emitter uses so the
/// two can never drift.
pub struct SsboLayout {
    /// SSBO-resident fields (image arrays excluded) — the BrievField table.
    pub fields: Vec<RunnerField>,
    /// Image-resident arrays with their HOST offsets (the BrievImageDesc
    /// table's host_offset). proj_offset unused.
    pub images: Vec<RunnerField>,
    /// The FULL host state size — image arrays count (the host %State
    /// still holds the flat arrays; only the device projection excludes
    /// them).
    pub state_bytes: u64,
    /// 2026-09-15 (Phase 3 enablement): the program's device projection
    /// extent — max(proj_offset + elem*count) over buffer fields. The
    /// shared device buffer and every per-launch allocation use this, so a
    /// kernel's full SSBO struct (all members, global offsets) always fits.
    pub program_bytes: u64,
}

/// 2026-09-15 (Phase 3 enablement): the kernel's touched state fields —
/// read/write buffers + scalar inputs + the index counter. The per-kernel
/// `BrievField` table and SSBO surface key off this.
pub fn kernel_touched_fields(shape: &crate::analysis::accel::KernelShape) -> Vec<String> {
    let mut touched: Vec<String> = shape
        .read_buffers
        .iter()
        .chain(shape.write_buffers.iter())
        .chain(shape.scalar_ins.iter())
        .cloned()
        .collect();
    if !shape.index_var.is_empty() {
        touched.push(shape.index_var.clone());
    }
    touched.sort();
    touched.dedup();
    touched
}

pub fn ssbo_layout(
    items: &[TopLevel],
    universe: &TypeUniverse,
    int_bits: u64,
    image_plans: &std::collections::HashMap<
        String,
        Vec<crate::analysis::image_storage::ImageStoragePlan>,
    >,
    reuse_map: Option<&std::collections::HashMap<String, String>>,
) -> Result<SsboLayout, String> {
    let mut sb = SpirvBuilder::new().with_universe(universe, int_bits);
    let mut fields = collect_state_fields(items);
    // 2026-09-02: arrays planned as images in ANY kernel are device-image
    // resident — excluded from the SSBO projection (the blob's SSBO struct
    // excluded them via set_image_plans; the field table must agree).
    // The HOST layout KEEPS them: the host %State still holds the flat
    // arrays, so host offsets of every field after an image array must
    // account for its bytes — the offset walk covers ALL fields.
    let mut plans_by_array: std::collections::HashMap<&str, u64> = std::collections::HashMap::new(); // array -> element count (w*h)
    for v in image_plans.values() {
        for p in v {
            plans_by_array.insert(p.array.as_str(), p.width as u64 * p.height as u64);
        }
    }
    fields.sort_by(|a, b| a.name.cmp(&b.name));
    let mut buffer_fields: Vec<crate::backend::spirv::lower::StateField> = Vec::new();
    for f in &fields {
        if !plans_by_array.contains_key(f.name.as_str()) {
            buffer_fields.push(f.clone());
        }
    }
    // Device offsets come from the ONE layout rule the kernel also uses
    // (vec4-eligible arrays 16B-aligned) — they can never drift. Computed
    // over the BUFFER fields only (the blob's SSBO struct).
    let pinned = crate::backend::spirv::lower::FnLowerer::seq_layout_fields(items);
    let proj_offsets = crate::backend::spirv::lower::FnLowerer::projection_offsets(
        &mut sb,
        &buffer_fields,
        reuse_map,
        &pinned,
    )?;
    let mut out = Vec::new();
    let mut images = Vec::new();
    let mut offset: u64 = 0;
    let mut proj_idx: usize = 0;
    for f in fields.into_iter() {
        let (elem, count, is_array, is_float) = match &f.ty {
            Type::Vector(inner, dims) => {
                let elems: u64 = dims
                    .iter()
                    .map(|d| match d {
                        crate::ast::Dimension::Anonymous(n) => *n as u64,
                        crate::ast::Dimension::Named(_, n) => *n as u64,
                    })
                    .product::<u64>()
                    .max(1);
                let e = sb.scalar_storage_bytes(inner.as_ref())?;
                let flt = sb.is_float_type(inner.as_ref())?;
                (e, elems, true, flt)
            }
            // 2026-09-14 (Matrix type plan): a shape-bearing Applied type
            // (Matrix<T,R,C>) is an array of the element type.
            Type::Applied(_, args) if sb.matrix_shape(&f.ty).is_some() => {
                let elem_ty = args.first().unwrap(); // shape-bearing ⇒ args present
                let (_, rows, cols) = sb.matrix_shape(&f.ty).unwrap();
                let e = sb.scalar_storage_bytes(elem_ty)?;
                let flt = sb.is_float_type(elem_ty)?;
                (e, rows * cols, true, flt)
            }
            other => {
                let e = sb.scalar_storage_bytes(other)?;
                let flt = sb.is_float_type(other)?;
                (e, 1, false, flt)
            }
        };
        if let Some(&img_count) = plans_by_array.get(f.name.as_str()) {
            // Image-resident: host offset only; the texel count comes from
            // the plan (w*h — the R32F texel is 4 bytes).
            images.push(RunnerField {
                name: f.name.clone(),
                offset,
                proj_offset: 0,
                elem_bytes: 4,
                count: img_count,
                is_array: true,
                type_is_float: true,
            });
        } else {
            out.push(RunnerField {
                name: f.name.clone(),
                offset,
                proj_offset: proj_offsets[proj_idx] as u64,
                elem_bytes: elem,
                count,
                is_array,
                type_is_float: is_float,
            });
            proj_idx += 1;
        }
        offset += elem as u64 * count;
    }
    // Phase 3 enablement: the program projection extent — the max end over
    // BUFFER fields (image arrays live outside the SSBO). Sized once, used
    // by every allocation.
    let program_bytes = out
        .iter()
        .map(|f| f.proj_offset + f.elem_bytes as u64 * f.count)
        .max()
        .unwrap_or(0);
    Ok(SsboLayout {
        state_bytes: offset,
        fields: out,
        images,
        program_bytes,
    })
}

/// 2026-09-15 (Phase 3 enablement): the program's seed set — ARRAY fields
/// whose first-use txn READS them (inputs). Kernel-written arrays are
/// device-produced and never seeded from stale host. With the write-first
/// reuse restriction, no two seeded (input) fields share a slot, so the
/// one-time seed never clobbers a live value. Falls back to ALL array
/// fields when no schedule is present (no reuse without one).
pub fn seed_field_names(
    schedule: Option<&crate::analysis::gpu_schedule::GpuSchedule>,
    fields: &[RunnerField],
) -> Vec<String> {
    fields
        .iter()
        .filter(|f| f.is_array)
        .filter(|f| {
            let Some(s) = schedule else { return true };
            let Some(first_txn) = s.array_first_use.get(&f.name) else {
                return false;
            };
            // The first txn touching this array READS it (input), not writes.
            s.reads
                .iter()
                .any(|(nm, bs)| nm == first_txn && bs.iter().any(|b| b == &f.name))
        })
        .map(|f| f.name.clone())
        .collect()
}

/// Phase 3 gating: the reuse map to apply, or `None` when the config flag
/// is off (default). The flag is off until the per-kernel field packing +
/// input-only seed land — without them the global pack would clobber
/// aliased slots. Shared by `emit_runner`, `prepare_run`, and the PTX
/// backend (whose kernel offsets must match the runner's aliased layout).
pub fn gated_reuse_map(
    schedule: Option<&crate::analysis::gpu_schedule::GpuSchedule>,
) -> Option<std::collections::HashMap<String, String>> {
    if !crate::config_tuning::ir_lowering().gpu_schedule_buffer_reuse {
        return None;
    }
    schedule.map(|s| s.reuse_map())
}

/// Emit a C `BrievField[]` table from a row subset. Empty tables get a
/// dummy row (zero-size C arrays are invalid; the runtime never iterates it
/// because the desc's n_fields is 0).
fn emit_briev_field_table(
    out: &mut String,
    table_name: &str,
    rows: &[&RunnerField],
    array_write_flag: impl Fn(&RunnerField) -> u32,
) {
    out.push_str(&format!("static BrievField {}[] = {{\n", table_name));
    if rows.is_empty() {
        out.push_str("    { 0, 0, 0, 0, 0, 0, 0 },\n");
    } else {
        for f in rows {
            out.push_str(&format!(
                "    {{ \"{}\", {}, {}, {}, {}, {}, {} }},\n",
                f.name,
                if f.is_array { 1 } else { 2 },
                f.offset,
                f.elem_bytes,
                f.count,
                if f.is_array { array_write_flag(f) } else { 0 },
                f.proj_offset
            ));
        }
    }
    out.push_str("};\n");
}

fn emit_cuda_scalar_inputs(out: &mut String, kernels: &[RunnerKernel], fields: &[RunnerField]) {
    let mut entries = String::new();
    for (index, kernel) in kernels.iter().enumerate() {
        let rows = kernel.cuda_scalar_reads.as_ref().and_then(|reads| {
            if kernel.ptx.is_empty() {
                return None;
            }
            let rows: Vec<_> = fields
                .iter()
                .filter(|field| !field.is_array && reads.contains(&field.name))
                .collect();
            (rows.len() == reads.len()).then_some(rows)
        });
        let Some(rows) = rows else {
            entries.push_str("    { NULL, 0 },\n");
            continue;
        };
        let name = format!("k{index}_cuda_scalars");
        emit_briev_field_table(out, &name, &rows, |_| 0);
        entries.push_str(&format!("    {{ {name}, {} }},\n", rows.len()));
    }
    out.push_str("static const struct { const BrievField *fields; uint32_t count; } cuda_scalar_inputs[] = {\n");
    out.push_str(&entries);
    out.push_str("};\n");
}

/// 2026-11-30: derive a recording candidate from flat CUDA dispatches in
/// scheduler order. Runtime guards still run, and replay requires an exact
/// command match. Removing this table leaves observed-batch replay intact.
fn cuda_replay_candidate(
    kernels: &[RunnerKernel],
    schedule: Option<&crate::analysis::gpu_schedule::GpuSchedule>,
    consts: &HashMap<String, Expr>,
) -> Option<Vec<(usize, i64)>> {
    let schedule = schedule?;
    if kernels.is_empty()
        || schedule.order.len() != kernels.len()
        || !schedule.fusions.is_empty()
        || schedule.chain_fusion.is_some()
    {
        return None;
    }
    let integer_consts = consts
        .iter()
        .filter_map(|(name, expr)| match expr {
            Expr::Decimal(value) => Some((name.clone(), *value)),
            _ => None,
        })
        .collect();
    schedule
        .order
        .iter()
        .map(|name| {
            let (index, kernel) = kernels.iter().enumerate().find(|(_, k)| k.name == *name)?;
            if !supports_cuda_replay_candidate(kernel) {
                return None;
            }
            let count = eval_count(&kernel.count_expr, &integer_consts)?;
            (count > 0).then_some((index, count))
        })
        .collect()
}

fn supports_cuda_replay_candidate(kernel: &RunnerKernel) -> bool {
    kernel.domain == KernelDomain::Shared
        && kernel.name == kernel.owner
        && !kernel.ptx.is_empty()
        && kernel.cuda_scalar_reads.as_ref().is_some_and(Vec::is_empty)
        && kernel.geometry == DispatchGeometry::Plain
        && kernel.work_cols.is_none()
        && !kernel.cooperative
        && !kernel.tiled
        && !kernel.tensor
        && !kernel.ptx_tensor
        && !kernel.fused_mma
}

fn emit_cuda_replay_candidate(out: &mut String, candidate: &[(usize, i64)]) {
    out.push_str(
        "static const struct { uint32_t kernel; uint64_t items; } cuda_replay_candidate[] = {\n",
    );
    for (index, count) in candidate {
        out.push_str(&format!("    {{ {index}, {count}ULL }},\n"));
    }
    out.push_str("    { 0, 0 },\n};\n");
}

/// 2026-11-29: ordinary runner kernels can use the schedule's node write set
/// for readback. Retain touched-array staging for raw images and transformed
/// schedules until each emitted image carries its own effects. To undo this
/// selection, emit the conservative write flag for every touched array.
fn runner_write_set<'a>(
    kernel: &RunnerKernel,
    program: &[TopLevel],
    schedule: Option<&'a crate::analysis::gpu_schedule::GpuSchedule>,
) -> Option<&'a [String]> {
    let schedule = schedule?;
    let name = &kernel.name;
    if name != &kernel.owner || program.iter().any(|item| {
        matches!(item, TopLevel::BadFn(f) if &f.name == name && f.target.as_deref() == Some("ptx"))
    }) {
        return None;
    }
    if schedule
        .fusions
        .iter()
        .any(|f| &f.producer == name || &f.consumer == name)
        || schedule
            .chain_fusion
            .as_ref()
            .is_some_and(|f| &f.producer == name || &f.middle == name || &f.consumer == name)
    {
        return None;
    }
    schedule
        .writes
        .iter()
        .find(|(node, _)| node == name)
        .map(|(_, fields)| fields.as_slice())
}

fn c_ident(name: &str) -> String {
    name.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect()
}

fn field_by_name<'a>(fields: &'a [RunnerField], name: &str) -> Option<&'a RunnerField> {
    fields.iter().find(|f| f.name == name)
}

/// Generate a C expression reading scalars / constant-indexed array
/// elements. Err names the unsupported construct (v1 surface).
fn emit_scalar_read(
    e: &Expr,
    fields: &[RunnerField],
    consts: &std::collections::HashMap<String, Expr>,
    out: &mut String,
) -> Result<(), String> {
    match e {
        Expr::Decimal(n) => {
            out.push_str(&format!("(long long){}", n));
            Ok(())
        }
        Expr::Float(v) => {
            out.push_str(&format!("(double){:e}", v));
            Ok(())
        }
        Expr::Bool(b) => {
            out.push_str(if *b { "1" } else { "0" });
            Ok(())
        }
        Expr::Identifier(name) => match field_by_name(fields, name) {
            Some(f) if !f.is_array => {
                let t = if f.type_is_float {
                    "double"
                } else {
                    "long long"
                };
                out.push_str(&format!("(*({}*)(state + {}))", t, f.offset));
                Ok(())
            }
            Some(f) => Err(format!(
                "scalar expression reads array '{}' — conditions and counts \
                 read scalar state only",
                f.name
            )),
            None => match consts.get(name) {
                Some(ce) => emit_scalar_read(ce, fields, consts, out),
                None => Err(format!("unknown state field or const '{}'", name)),
            },
        },
        Expr::BinaryOp(kind, l, r) => {
            let op = match kind {
                BinaryOpKind::Add => " + ",
                BinaryOpKind::Sub => " - ",
                BinaryOpKind::Mul => " * ",
                BinaryOpKind::Div => " / ",
                BinaryOpKind::Mod => " % ",
                BinaryOpKind::Lt => " < ",
                BinaryOpKind::Gt => " > ",
                BinaryOpKind::Le => " <= ",
                BinaryOpKind::Ge => " >= ",
                BinaryOpKind::Eq => " == ",
                BinaryOpKind::Neq => " != ",
                BinaryOpKind::And => " && ",
                BinaryOpKind::Or => " || ",
                BinaryOpKind::BitAnd => " & ",
                BinaryOpKind::BitOr => " | ",
                BinaryOpKind::BitXor => " ^ ",
                BinaryOpKind::Shl => " << ",
                BinaryOpKind::Shr => " >> ",
                BinaryOpKind::Concat => return Err("string concat in a scalar condition".into()),
            };
            out.push('(');
            emit_scalar_read(l, fields, consts, out)?;
            out.push_str(op);
            emit_scalar_read(r, fields, consts, out)?;
            out.push(')');
            Ok(())
        }
        Expr::UnaryOp(kind, e) => {
            let op = match kind {
                UnaryOpKind::Neg => "(-",
                UnaryOpKind::Not => "(!",
                UnaryOpKind::BitNot => "(~",
            };
            out.push_str(op);
            emit_scalar_read(e, fields, consts, out)?;
            out.push(')');
            Ok(())
        }
        Expr::BeginProgram => {
            // The counter fast-forward makes `[i < N]` false after the pass;
            // the entry marker adds nothing to termination here.
            out.push_str("1");
            Ok(())
        }
        Expr::Index(obj, idx) => {
            let Some(fname) = field_name_of_expr(obj) else {
                return Err("indexed read of a non-field expression".into());
            };
            let Some(fd) = field_by_name(fields, fname) else {
                return Err(format!("unknown array '{}'", fname));
            };
            let Expr::Decimal(k) = idx.as_ref() else {
                return Err(format!(
                    "array '{}' read with a non-constant index in a scalar \
                     expression (v1 reads constants only)",
                    fname
                ));
            };
            if *k < 0 || *k as u64 >= fd.count {
                return Err(format!(
                    "index {k} exceeds array '{fname}' with {} elements",
                    fd.count
                ));
            }
            let t = match (fd.type_is_float, fd.elem_bytes) {
                (true, 4) => "float",
                (true, 8) => "double",
                (false, 8) => "int64_t",
                (false, 4) => "int32_t",
                (false, 2) => "int16_t",
                (false, 1) => "int8_t",
                _ => return Err(format!("unsupported host observation width for '{fname}'")),
            };
            let delta = *k as u64 * u64::from(fd.elem_bytes);
            out.push_str(&format!(
                "ABV_INDEX({t}, {}, {})",
                fd.offset + delta,
                fd.proj_offset + delta
            ));
            Ok(())
        }
        other => Err(format!(
            "unsupported scalar-expression construct ({:?}) — the runner v1 \
             evaluates literals, state fields, arithmetic, comparisons, logic",
            std::mem::discriminant(other)
        )),
    }
}

fn field_name_of_expr(e: &Expr) -> Option<&str> {
    match e {
        Expr::Identifier(n) => Some(n),
        _ => None,
    }
}

/// A standalone runner cannot publish host array writes to resident device
/// buffers. Use the typed import boundary for host-owned inputs.
fn host_array_write_error(name: &str) -> String {
    format!(
        "host node writes array '{name}' in the standalone GPU runner\n  \
         why:  host array writes are not synchronized with device buffers\n  \
         fix:  write the array in a native .bv host and pass it to the accelerator via \
         `import gpu: \"./kernel.abv\"` and its typed `gpu.run` interface"
    )
}

/// Keep the frontend reason when a rejected counted kernel also cannot
/// execute in the standalone runner's host path (#272, 2026-12-16).
fn runner_node_error(
    name: &str,
    accel: Option<&HashMap<String, AccelEntry>>,
    host_error: String,
) -> String {
    let Some(entry) = accel.and_then(|entries| entries.get(name)) else {
        return host_error;
    };
    let shape = &entry.shape;
    if shape.eligible || shape.count_expr.is_none() || shape.reasons.is_empty() {
        return host_error;
    }
    format!(
        "node '{name}' is not GPU-eligible:\n  {}",
        shape.reasons.join("\n  ")
    )
}

fn emit_host_stmt(
    s: &Statement,
    fields: &[RunnerField],
    consts: &std::collections::HashMap<String, Expr>,
    out: &mut String,
    exited: &mut bool,
) -> Result<(), String> {
    match s {
        Statement::Assign(lhs, rhs) => {
            let name = match lhs {
                Expr::Identifier(name) => name,
                Expr::Index(array, _) => {
                    return Err(host_array_write_error(
                        field_name_of_expr(array).unwrap_or("<expression>"),
                    ));
                }
                _ => return Err("assignment to a non-field target".into()),
            };
            let Some(fd) = field_by_name(fields, name) else {
                return Err(format!("assignment to unknown field '{}'", name));
            };
            if fd.is_array {
                return Err(host_array_write_error(name));
            }
            let t = if fd.type_is_float {
                "double"
            } else {
                "long long"
            };
            out.push_str(&format!("      *({}*)(state + {}) = ", t, fd.offset));
            emit_scalar_read(rhs, fields, consts, out)?;
            out.push_str(";\n");
            Ok(())
        }
        // 2026-09-14 (gpu_schedule Phase 0): `term` in a HOST node is the
        // node's own convergence checkpoint — this firing is done, the node
        // will re-check its pre next pass. Only `endprogram` exits the
        // reactor loop (the scheduler must reach LATER nodes; a mid-program
        // `term` jumping to `done` would skip gemm2 in a GEMM chain).
        Statement::Term(_) | Statement::Tail(_) => Ok(()),
        Statement::EndProgram(_) => {
            *exited = true;
            Ok(())
        }
        other => Err(format!(
            "the generated GPU runner cannot express this host statement: `{}`\n  \
             why:  the runner drives the kernel from C; its host surface is let / \
             assign / expression over integers, plus term and endprogram\n  \
             fix:  move this statement into a `node` that runs on the CPU lane, or \
             keep it out of the program that emits a runner",
            super::stmt_excerpt(other)
        )),
    }
}

/// Emit the full self-contained runner C source. `kernels` = one entry per
/// eligible node; each SPIR-V binary is a separate module whose entry point
/// is "main".
// 2026-11-29 (ABV runner parity): keep array observations on the CLI
// after switching to the same executable scheduler as the build artifact.
fn emit_run_summary(out: &mut String, fields: &[RunnerField]) {
    out.push_str("#ifdef BRIEV_RUN_SUMMARY\n");
    for field in fields.iter().filter(|f| f.is_array && f.count > 0) {
        let (ty, spec, cast) = match (field.elem_bytes, field.type_is_float) {
            (2, _) => ("uint16_t", "0x%04x", "(unsigned)"),
            (4, true) => ("float", "%.4f", "(double)"),
            (8, true) => ("double", "%.4f", ""),
            (1, _) => ("int8_t", "%lld", "(long long)"),
            (4, _) => ("int32_t", "%lld", "(long long)"),
            (8, _) => ("int64_t", "%lld", "(long long)"),
            _ => continue,
        };
        let first = field.offset;
        let last_index = field.count - 1;
        let last = first + last_index * u64::from(field.elem_bytes);
        let name = &field.name;
        out.push_str(&format!(
            "  {{ {ty} first, last; memcpy(&first, state + {first}, sizeof(first)); memcpy(&last, state + {last}, sizeof(last)); printf(\"[run]   {name}[0] = {spec} | {name}[{last_index}] = {spec}\\n\", {cast}first, {cast}last); }}\n"
        ));
    }
    out.push_str("#endif\n");
}

/// The C binding table and native import share these checked representations.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AbvElement {
    I64,
    F32,
    U8,
    I8,
}

impl AbvElement {
    pub fn c_name(self) -> &'static str {
        match self {
            Self::I64 => "BRIEV_ABV_I64",
            Self::F32 => "BRIEV_ABV_F32",
            Self::U8 => "BRIEV_ABV_U8",
            Self::I8 => "BRIEV_ABV_I8",
        }
    }

    /// Briev spelling of the host-side port element. Width and signedness
    /// are ABI facts, not a property of the accelerated module's alias.
    pub fn briev_name(self) -> &'static str {
        match self {
            Self::I64 => "Int",
            Self::F32 => "Float32",
            Self::U8 => "Byte",
            Self::I8 => "Int8",
        }
    }
}

pub struct AbvPort {
    pub name: String,
    pub element: AbvElement,
    pub count: u64,
    pub input: bool,
    pub output: bool,
}

pub struct RunnerArtifact {
    pub source: String,
    /// Present only when the whole schedule supports typed host calls.
    pub ports: Option<Vec<AbvPort>>,
}

fn abv_array_type(
    fields: &HashMap<String, crate::ast::Type>,
    builder: &mut SpirvBuilder,
    field: &RunnerField,
) -> Option<AbvElement> {
    use crate::casting::graph::SpirvShape;
    let crate::ast::Type::Vector(element, dims) = fields.get(&field.name)? else {
        return None;
    };
    if dims.len() != 1 || field.count == 0 {
        return None;
    }
    match (builder.shape_of(element).ok()?, field.elem_bytes) {
        (
            SpirvShape::Int {
                bits: 64,
                signed: true,
            },
            8,
        ) => Some(AbvElement::I64),
        (SpirvShape::Float { bits: 32 }, 4) => Some(AbvElement::F32),
        // 2026-12-18 (#281): width/signedness come from the casting graph;
        // the host ABI distinguishes exactly one byte per element.
        (
            SpirvShape::Int {
                bits: 8,
                signed: false,
            },
            1,
        ) => Some(AbvElement::U8),
        (
            SpirvShape::Int {
                bits: 8,
                signed: true,
            },
            1,
        ) => Some(AbvElement::I8),
        _ => None,
    }
}

fn emit_abv_fields(
    out: &mut String,
    source: (&[TopLevel], &[RunnerField]),
    seed: &[String],
    schedule: Option<&crate::analysis::gpu_schedule::GpuSchedule>,
    builder: &mut SpirvBuilder,
) -> Vec<AbvPort> {
    let (program, fields) = source;
    let types = collect_state_fields(program)
        .into_iter()
        .map(|field| (field.name, field.ty))
        .collect();
    let mut ports = Vec::new();
    out.push_str("static const AbvField abv_fields[] = {\n");
    for field in fields {
        let Some(element) = abv_array_type(&types, builder, field) else {
            continue;
        };
        // Eligibility below excludes kernels with unknown emitted writes.
        let input = seed.contains(&field.name);
        let output = schedule.is_some_and(|schedule| {
            schedule
                .writes
                .iter()
                .any(|(_, writes)| writes.contains(&field.name))
        });
        out.push_str(&format!(
            "  {{ \"{}\", {}, {}, {}, {}, {}, {} }},\n",
            field.name,
            element.c_name(),
            field.count,
            field.offset,
            field.count * u64::from(field.elem_bytes),
            u32::from(input),
            u32::from(output),
        ));
        if input || output {
            ports.push(AbvPort {
                name: field.name.clone(),
                element,
                count: field.count,
                input,
                output,
            });
        }
    }
    out.push_str("  {0},\n};\n");
    ports
}

fn supports_abv_host(
    program: &[TopLevel],
    kernels: &[RunnerKernel],
    schedule: Option<&crate::analysis::gpu_schedule::GpuSchedule>,
) -> bool {
    !kernels.is_empty()
        && kernels.iter().all(|kernel| {
            kernel.domain == KernelDomain::Shared
                && kernel.image_plans.is_empty()
                && runner_write_set(kernel, program, schedule).is_some()
        })
}

fn emit_abv_entry(out: &mut String, supported: bool) {
    out.push_str("#else\n#define ABV_STATUS(status) ((status) != BRIEV_ABV_OK)\n#endif\n");
    out.push_str(
        "static int abv_fail(int status) {\n#ifdef BRIEV_ABV_PREPARED\n  if (abv_session) return status;\n#endif\n  (briev_accel_shutdown)(); return ABV_STATUS(status); }\n",
    );
    out.push_str("#ifndef ABV_INDEX\n#define ABV_INDEX(t,h,p) (*(t*)(state+(h)))\n#endif\n");
    out.push_str("int main(void) {\n");
    out.push_str("#ifdef BRIEV_ABV_LIBRARY\n");
    if !supported {
        out.push_str("  return BRIEV_ABV_UNSUPPORTED;\n");
    }
    out.push_str("  AbvBinding resolved[sizeof(abv_fields) / sizeof(abv_fields[0])];\n");
    out.push_str(
        "  if (!abv_resolve(bindings, count, abv_fields, sizeof(resolved) / sizeof(resolved[0]) - 1, resolved)) return BRIEV_ABV_INVALID_BINDING;\n",
    );
    out.push_str("#ifdef BRIEV_ABV_PREPARED\n  if (abv_session) goto schedule_prepared;\n#endif\n  memset(state, 0, sizeof(state));\n#endif\n");
    out.push_str("  seed_state();\n");
    out.push_str("#ifdef BRIEV_ABV_LIBRARY\n  abv_copy_inputs(resolved, count, state);\n#endif\n");
}

pub fn emit_runner(
    program: &[TopLevel],
    universe: &TypeUniverse,
    int_bits: u64,
    kernels: &[RunnerKernel],
    schedule: Option<&crate::analysis::gpu_schedule::GpuSchedule>,
) -> Result<String, String> {
    Ok(emit_runner_artifact(program, universe, int_bits, kernels, schedule)?.source)
}

pub fn emit_runner_artifact(
    program: &[TopLevel],
    universe: &TypeUniverse,
    int_bits: u64,
    kernels: &[RunnerKernel],
    schedule: Option<&crate::analysis::gpu_schedule::GpuSchedule>,
) -> Result<RunnerArtifact, String> {
    emit_runner_with_rejections(
        program,
        universe,
        int_bits,
        kernels,
        RunnerAnalysis {
            schedule,
            accel: None,
        },
    )
}

pub fn emit_runner_with_analysis(
    program: &[TopLevel],
    universe: &TypeUniverse,
    int_bits: u64,
    kernels: &[RunnerKernel],
    analysis: &crate::backend::AnalysisResults,
) -> Result<RunnerArtifact, String> {
    emit_runner_with_rejections(
        program,
        universe,
        int_bits,
        kernels,
        RunnerAnalysis {
            schedule: Some(&analysis.gpu_schedule),
            accel: Some(&analysis.accel),
        },
    )
}

struct RunnerAnalysis<'a> {
    schedule: Option<&'a crate::analysis::gpu_schedule::GpuSchedule>,
    accel: Option<&'a HashMap<String, AccelEntry>>,
}

fn emit_runner_with_rejections(
    program: &[TopLevel],
    universe: &TypeUniverse,
    int_bits: u64,
    kernels: &[RunnerKernel],
    analysis: RunnerAnalysis<'_>,
) -> Result<RunnerArtifact, String> {
    let RunnerAnalysis { schedule, accel } = analysis;
    let reuse = gated_reuse_map(schedule);
    let layout = ssbo_layout(
        program,
        universe,
        int_bits,
        &kernels
            .iter()
            .map(|k| (k.name.clone(), k.image_plans.clone()))
            .collect(),
        reuse.as_ref(),
    )?;
    let program_bytes = layout.program_bytes;
    let fields = layout.fields;
    // Module consts (literals only) usable in conditions, counts and bodies.
    let mut consts: std::collections::HashMap<String, Expr> = Default::default();
    for item in program {
        if let TopLevel::Constant(c) = item {
            if matches!(c.expr, Expr::Decimal(_) | Expr::Float(_)) {
                consts.insert(c.name.clone(), c.expr.clone());
            }
        }
    }
    let total: u64 = layout.state_bytes;
    let mut out = String::new();

    out.push_str("// Generated by brievc - .abv standalone runner. Do not edit.\n");
    out.push_str(
        "#include <stdio.h>\n#include <stdlib.h>\n#include <string.h>\n#include <stdint.h>\n\n",
    );
    out.push_str("#include \"briev_accel_rt.h\"\n\n");
    out.push_str(&format!("static unsigned char state[{}];\n", total + 64));
    for f in &fields {
        let t = if f.type_is_float {
            "double"
        } else {
            "long long"
        };
        out.push_str(&format!(
            "#define S_{} (*({}*)(state + {}))\n",
            c_ident(&f.name),
            t,
            f.offset
        ));
    }
    for (i, k) in kernels.iter().enumerate() {
        out.push_str(&format!("static const uint8_t k{}[] = {{", i));
        for (j, b) in k.spirv.iter().enumerate() {
            if j % 20 == 0 {
                out.push('\n');
            }
            out.push_str(&format!("{},", b));
        }
        out.push_str("\n};\n");
        out.push_str(&format!(
            "static const uint32_t k{}_len = {}u;\n",
            i,
            k.spirv.len()
        ));
        // 2026-11-08 (Stage F): OpenCL-flavored image (Level Zero/NEO).
        if k.opencl_spirv.is_empty() {
            out.push_str(&format!(
                "static const uint8_t ko{}[1] = {{0}};\nstatic const uint32_t ko{}_len = 0u;\n",
                i, i
            ));
        } else {
            out.push_str(&format!("static const uint8_t ko{}[] = {{", i));
            for (j, b) in k.opencl_spirv.iter().enumerate() {
                if j % 20 == 0 {
                    out.push('\n');
                }
                out.push_str(&format!("{},", b));
            }
            out.push_str("\n};\n");
            out.push_str(&format!(
                "static const uint32_t ko{}_len = {}u;\n",
                i,
                k.opencl_spirv.len()
            ));
        }
        // 2026-09-17 (M2.0): the CUDA-lane image (PTX text or cubin —
        // cuModuleLoadData accepts both). A dummy 1-byte array keeps the
        // positional desc initializer total when a kernel has no CUDA
        // image (kp_len = 0 → the runtime's per-driver skip contract).
        if k.ptx.is_empty() {
            out.push_str(&format!(
                "static const uint8_t kp{}[1] = {{0}};\nstatic const uint32_t kp{}_len = 0u;\n",
                i, i
            ));
        } else {
            out.push_str(&format!("static const uint8_t kp{}[] = {{", i));
            for (j, b) in k.ptx.iter().enumerate() {
                if j % 20 == 0 {
                    out.push('\n');
                }
                out.push_str(&format!("{},", b));
            }
            out.push_str("\n};\n");
            out.push_str(&format!(
                "static const uint32_t kp{}_len = {}u;\n",
                i,
                k.ptx.len()
            ));
        }
    }
    // The GLOBAL table — host layout, scalar reads, prints (all buffer
    // fields). Phase 3 enablement: the per-kernel tables below are what
    // each desc actually packs; this one is the union for diagnostics.
    emit_briev_field_table(
        &mut out,
        "fields",
        &fields.iter().collect::<Vec<_>>(),
        |_| 1,
    );
    // Phase 3 enablement: the program SEED table — input arrays only (their
    // first-use txn reads them). The one-time resident seed uploads these;
    // kernel-written arrays are device-produced. Write-first reuse targets
    // are disjoint from inputs, so the seed never clobbers a live slot.
    let seed_names = seed_field_names(schedule, &fields);
    let seed_rows: Vec<&RunnerField> = fields
        .iter()
        .filter(|f| seed_names.iter().any(|n| n == &f.name))
        .collect();
    emit_briev_field_table(&mut out, "seed_fields", &seed_rows, |_| 1);
    // Per-kernel touched tables — no kernel packs a field it does not touch.
    for (i, k) in kernels.iter().enumerate() {
        let rows: Vec<&RunnerField> = fields
            .iter()
            .filter(|f| k.touched_fields.iter().any(|n| n == &f.name))
            .collect();
        let writes = runner_write_set(k, program, schedule);
        emit_briev_field_table(&mut out, &format!("k{}_fields", i), &rows, |f| {
            writes.map_or(crate::accel_rt::BRIEV_FIELD_WRITE_UNKNOWN, |fields| {
                u32::from(fields.contains(&f.name))
            })
        });
    }
    // 2026-09-02 (plan 2026-09-02-image-and-dehashtag, revised): the image
    // tables — one shared table per kernel set (the kernel's SSBO excluded
    // image arrays; the host %State still holds the flat arrays).
    // The image table's host offsets come from the layout (image arrays
    // sit in the HOST state layout; the projection excludes them); the
    // width/height come from the plans.
    let mut all_images: Vec<(&RunnerField, u32, u32)> = Vec::new(); // (field, w, h)
    for img in &layout.images {
        for k in kernels {
            if let Some(p) = k.image_plans.iter().find(|p| p.array == img.name) {
                all_images.push((img, p.width as u32, p.height as u32));
                break;
            }
        }
    }
    if all_images.is_empty() {
        // Zero-size arrays are invalid C — a dummy row every kernel
        // ignores (its n_images is 0).
        out.push_str("static BrievImageDesc images[1] = { { 0, 0, 0, 0, 0 } };\n");
    } else {
        out.push_str("static BrievImageDesc images[] = {\n");
        for (img, w, h) in &all_images {
            out.push_str(&format!(
                "    {{ \"{}\", {}, {}, {}, {} }},\n",
                img.name, img.offset, w, h, 1u32 /* BRIEV_IMAGE_FORMAT_R32F */
            ));
        }
        out.push_str("};\n");
    }
    out.push_str("static BrievKernelDesc descs[] = {\n");
    for (i, k) in kernels.iter().enumerate() {
        // host_offset patch: the runner emits the table with placeholder
        // offsets, then computes them from the state layout below.
        // Phase 3 enablement: each desc references its OWN touched table;
        // the shared seed table + program_bytes are appended (C tail).
        let ntouched = fields
            .iter()
            .filter(|f| k.touched_fields.iter().any(|n| n == &f.name))
            .count();
        out.push_str(&format!(
            "    {{ \"{}\", k{}, k{}_len, {}, k{}_fields, {}, images, {}, {}, {}ULL, seed_fields, {}, kp{}, kp{}_len, {}, ko{}, ko{}_len }},\n",
            c_ident(&k.name),
            i,
            i,
            ntouched,
            i,
            k.image_plans.len(),
            k.block_threads,
            k.shared_bytes,
            program_bytes,
            seed_rows.len(),
            i,
            i,
            k.block_per_workitem as u32,
            i,
            i,
        ));
    }
    out.push_str(&format!(
        "}};\nstatic const uint32_t N_KERNELS = {};\n",
        kernels.len()
    ));

    // seed_state: literal + get_env_int! initializers.
    out.push_str("static void seed_state(void) {\n");
    for item in program {
        let stmt = match item {
            TopLevel::Statement(s) => s.as_ref(),
            _ => continue,
        };
        let Statement::Let {
            name,
            expr: Some(e),
            ..
        } = stmt
        else {
            continue;
        };
        let Some(fd) = field_by_name(&fields, name) else {
            continue;
        };
        if fd.is_array {
            continue;
        }
        let t = if fd.type_is_float {
            "double"
        } else {
            "long long"
        };
        match e {
            Expr::Decimal(n) => {
                out.push_str(&format!("  *({}*)(state + {}) = {}LL;\n", t, fd.offset, n));
            }
            Expr::Float(v) => {
                out.push_str(&format!("  *({}*)(state + {}) = {:e};\n", t, fd.offset, v));
            }
            Expr::Call(cname, args, _) if cname == "get_env_int!" || cname == "get_env_int#" => {
                let key = match args.first() {
                    Some(Expr::Quoted(q)) => String::from_utf8_lossy(q).to_string(),
                    _ => continue,
                };
                out.push_str(&format!(
                    "  {{ const char* e = getenv(\"{}\"); *({}*)(state + {}) = e ? atoll(e) : 0; }}\n",
                    key, t, fd.offset
                ));
            }
            _ => {}
        }
    }
    out.push_str("}\n\n");

    // Scheduler: one pass per iteration, declared node order, exit on
    // convergence. Kernel nodes dispatch resident-mode and fast-forward
    // their counter; host nodes run their scalar bodies.
    out.push_str("#ifdef BRIEV_ABV_LIBRARY\n");
    out.push_str("#ifdef BRIEV_ABV_PREPARED\n");
    emit_cuda_scalar_inputs(&mut out, kernels, &fields);
    let candidate = cuda_replay_candidate(kernels, schedule, &consts).unwrap_or_default();
    emit_cuda_replay_candidate(&mut out, &candidate);
    out.push_str(include_str!("abv_prepared.inc"));
    out.push_str("#endif\n");
    out.push_str(include_str!("abv_host.inc"));
    let ports = emit_abv_fields(
        &mut out,
        (program, &fields),
        &seed_names,
        schedule,
        &mut SpirvBuilder::new().with_universe(universe, int_bits),
    );
    let supported = supports_abv_host(program, kernels, schedule);
    emit_abv_entry(&mut out, supported);
    out.push_str(
        "  if (!briev_accel_init(descs, N_KERNELS)) { fprintf(stderr, \"briev: no GPU device available\\n\"); return abv_fail(BRIEV_ABV_DEVICE_ERROR); }\n",
    );
    out.push_str("#ifdef BRIEV_ABV_PREPARED\nschedule_prepared: ;\n#endif\n");
    out.push_str("  long guard = 0;\n");
    out.push_str("  for (;;) {\n");
    out.push_str(
        "    if (++guard > 2000000000L) { fprintf(stderr, \"briev: run cap reached\\n\"); return abv_fail(BRIEV_ABV_RUN_LIMIT); }\n",
    );
    out.push_str(
        "#ifdef BRIEV_ABV_PREPARED\n    if (abv_fault) return BRIEV_ABV_DEVICE_ERROR;\n#endif\n",
    );
    out.push_str("    int fired = 0;\n");
    let mut done_label_used = false;
    // 2026-09-14 (gpu_schedule Phase 1): iterate the node DAG's
    // producer-before-consumer topological order when the frontend computed
    // one (fallback: declaration order). The author's `phase` scalars become
    // redundant — the DAG orders the launches and the shared device state
    // carries the array flow.
    let nodes = crate::analysis::gpu_schedule::scheduled_nodes(program);
    let txn_by_name: std::collections::HashMap<&str, &Transaction> =
        nodes.map(|t| (t.name.as_str(), t)).collect();
    let order: Vec<&str> = match schedule {
        Some(s) if !s.order.is_empty() => s.order.iter().map(|n| n.as_str()).collect(),
        _ => crate::analysis::gpu_schedule::scheduled_nodes(program)
            .map(|t| t.name.as_str())
            .collect(),
    };
    for name in order {
        let Some(t) = txn_by_name.get(name) else {
            continue;
        };
        let t: &Transaction = t;
        // 2026-09-15 (Phase 4b — emergent chain fusion): the schedule's ONE
        // fused kernel covers the producer + middle + consumer in a single
        // launch. Dispatch it at the producer's order position; the
        // middle/consumer nodes are absorbed.
        if let Some(s) = schedule {
            if let Some(cf) = &s.chain_fusion {
                if try_emit_chain_fusion(&mut out, t, &cf, &kernels, &fields, &consts)? {
                    continue;
                }
            }
        }
        // 2026-09-14 (gpu_schedule Phase 4a): an epilogue-fused consumer's
        // work is done by its producer's kernel — skip its dispatch entirely.
        if let Some(s) = schedule {
            if let Some(f) = s.fusions.iter().find(|f| f.consumer == *name) {
                // 2026-09-14: epilogue-fused consumers drop their dispatch —
                // the producer's kernel applies the scale. The schedule gates
                // f16 fusions on the f16-acc tier (fusion_applies); f32 always
                // fuses. Mirror that so a consumer the PTX path did not build
                // is skipped (never dispatched as a host node).
                let fuses = fields
                    .iter()
                    .find(|fl| fl.name == f.in_field)
                    .map(|fl| {
                        crate::analysis::gpu_schedule::fusion_applies(
                            fl.elem_bytes as u64,
                            crate::config_tuning::ir_lowering().ptx_tensor_f16acc,
                        )
                    })
                    .unwrap_or(false);
                if fuses {
                    out.push_str(&format!(
                        "    // node '{}' fused into its producer's epilogue (skipped)\n",
                        name
                    ));
                    continue;
                }
            }
        }
        let name = &t.name;
        let mut pre = String::new();
        emit_scalar_read(&t.contract.pre_condition, &fields, &consts, &mut pre)?;
        let kidx = kernels.iter().position(|k| k.name == *name);
        if let Some(k) = kidx.map(|i| &kernels[i]) {
            // KERNEL node: dispatch + counter fast-forward (the pass covers
            // every work item, so `i = N` makes the pre false next pass).
            emit_kernel_node(
                &mut out,
                t,
                k,
                kidx.unwrap(),
                &KernelCtx {
                    fields: &fields,
                    consts: &consts,
                    kernels,
                },
            );
            continue;
        }
        // HOST node: scalar body.
        let mut body = String::new();
        let mut exited = false;
        for s in &t.body {
            emit_host_stmt(s, &fields, &consts, &mut body, &mut exited)
                .map_err(|error| runner_node_error(name, accel, error))?;
            if exited {
                break;
            }
        }
        out.push_str(&format!("    // host node '{}'\n", name));
        out.push_str(&format!("    if ({}) {{\n", pre));
        out.push_str(&format!("      fired = 1;\n{}\n", body));
        if exited {
            out.push_str("      goto done;\n");
            done_label_used = true;
        }
        out.push_str("    }\n");
    }
    out.push_str("    if (!fired) break;\n");
    out.push_str("  }\n");
    if done_label_used {
        out.push_str("done:\n");
    }
    // 2026-09-17 (M2a): resident launches leave array results ON DEVICE
    // ("arrays stay device-resident until briev_accel_download") — the
    // observability prints read HOST state, so pull every resident kernel's
    // projection back before dumping scalars. Without this, device-local
    // runs (device-local working set ON) printed the PRIME launch's stale
    // values and multi-row cooperative results never reached the host.
    out.push_str("#ifdef BRIEV_ABV_LIBRARY\n");
    out.push_str("#ifdef BRIEV_ABV_PREPARED\n  if (abv_session) return abv_fault ? BRIEV_ABV_DEVICE_ERROR : BRIEV_ABV_OK;\n#endif\n");
    out.push_str("  abv_copy_outputs(resolved, count, state);\n  (briev_accel_shutdown)();\n  return BRIEV_ABV_OK;\n#else\n");
    for (i, k) in kernels.iter().enumerate() {
        out.push_str(&format!("  briev_accel_download({}, state);\n", i));
    }
    emit_run_summary(&mut out, &fields);
    // Observability: dump scalar state.
    for f in &fields {
        if f.is_array {
            continue;
        }
        if f.type_is_float {
            out.push_str(&format!(
                "  printf(\"{} = %f\\n\", S_{});\n",
                f.name,
                c_ident(&f.name)
            ));
        } else {
            out.push_str(&format!(
                "  printf(\"{} = %lld\\n\", S_{});\n",
                f.name,
                c_ident(&f.name)
            ));
        }
    }
    out.push_str("  briev_accel_shutdown();\n  return 0;\n#endif\n}\n");
    Ok(RunnerArtifact {
        source: out,
        ports: supported.then_some(ports),
    })
}

/// 2026-10-01 (KernelPlan Phase 2.4, plan
/// 2026-09-30-kernel-plan-and-per-target-lowering.md §7/§12 item 5): one
/// eligible node → its runner kernel, extracted from `build_kernels`.
/// Two arms, one body: `kplan: None` is the legacy inline path (flag 0,
/// byte-identical); `Some(..)` is the strangler adapter arm — the plan
/// gates emission on node identity and its disjoint-work-item proof
/// before the same emitter runs. Wiring:
/// `backend::gpu_lowering::SpirvLowering`. The GemmPlan / cooperative /
/// tensor probes stay inside: the SPIR-V emitter derives them itself
/// (codegen decisions the plan does not yet carry — plan §7 narrowing).
/// Named `emit_node_kernel` — `emit_kernel_node` is already the runner
/// transaction emitter below.
pub(crate) fn emit_node_kernel(
    ctx: &crate::backend::gpu_lowering::SpirvNodeCtx<'_>,
    kplan: Option<&crate::analysis::kernel_plan::KernelPlan>,
) -> Result<RunnerKernel, String> {
    crate::backend::gpu_lowering::admission_gates(&ctx.name, kplan)?;
    let int_bits = ctx.int_bits;
    let reuse_map = ctx.reuse_map;
    let crate::backend::gpu_lowering::SpirvNodeCtx {
        name,
        shape,
        program,
        universe,
        kplans,
        ..
    } = ctx;
    let mut sb = SpirvBuilder::new().with_universe(universe, int_bits);
    let cooperative = crate::backend::spirv::kernel::is_cooperative_shape(shape);
    let plan = crate::backend::spirv::gemm::GemmPlan::match_stmts(shape, program);
    let tensor = plan.is_some()
        && crate::config_tuning::ir_lowering().spirv_coopmat
        && plan.as_ref().map_or(false, |p| p.tensor_tier_eligible())
        && {
            // f16 operands (same shape_of check as the kernel hook —
            // rule 19: through the casting graph, never a name match).
            let mut sb =
                crate::backend::spirv::SpirvBuilder::new().with_universe(universe, int_bits);
            let sfields = crate::backend::spirv::lower::collect_state_fields(program);
            let elem = |name: &str| -> Option<Type> {
                sfields
                    .iter()
                    .find(|f| f.name == name)
                    .and_then(|f| match &f.ty {
                        Type::Vector(inner, _) => Some((**inner).clone()),
                        other => Some(other.clone()),
                    })
            };
            match (elem("a"), elem("b"), elem("y")) {
                (Some(ae), Some(be), Some(ye)) => {
                    crate::backend::spirv::gemm::fields_are_f16(&mut sb, &ae, &be, &ye)
                }
                _ => false,
            }
        };
    // Phase 3 enablement: the kernel's touched field set — read/write
    // buffers + scalar inputs + the index counter. Drives the per-kernel
    // BrievField table (no foreign field packed, no alias clobber).
    let touched = kernel_touched_fields(shape);
    let surface = crate::backend::spirv::kernel::KernelSurface {
        images: kplans,
        reuse_map,
        gemm_body: std::cell::Cell::new(crate::backend::spirv::kernel::GemmBody::Naive),
    };
    crate::backend::spirv::kernel::emit_kernel(
        &mut sb,
        "main",
        shape,
        program,
        cooperative,
        &surface,
    )?;
    // 2026-11-08 (Stage F): project the SAME plan through the OpenCL flavor
    // (kernel-arg state, entry `briev_kernel`). Capability boundaries (GEMM,
    // images, f16) leave the image empty — the Level Zero/NEO lanes then
    // fall through to the Vulkan blob for that kernel.
    let opencl_spirv = {
        let mut osb = SpirvBuilder::new_opencl().with_universe(universe, int_bits);
        match crate::backend::spirv::kernel::emit_kernel(
            &mut osb,
            "main",
            shape,
            program,
            cooperative,
            &surface,
        )
        .and_then(|_| osb.build())
        {
            Ok(bytes) => bytes,
            Err(e) => {
                if std::env::var_os("BRIEV_ACCEL_EXPLAIN").is_some() {
                    eprintln!("[accel] node '{}' has no OpenCL projection: {}", name, e);
                }
                Vec::new()
            }
        }
    };
    // The dispatch flag keys on the body the emitter CHOSE — one decision,
    // never drifting between the kernel and the launch contract.
    let tiled = surface.gemm_body.get() == crate::backend::spirv::kernel::GemmBody::TiledShared;
    let kernel = RunnerKernel {
        name: name.clone(),
        spirv: sb.build()?,
        opencl_spirv,
        image_plans: kplans.clone(),
        index_var: shape.index_var.clone(),
        count_expr: shape.count_expr.clone().unwrap_or(Expr::Decimal(0)),
        work_cols: shape.work_cols,
        cooperative,
        tiled,
        tensor,
        // The same clamp the kernel emitter used — one source of truth.
        tensor_tile_rows: if tensor {
            plan.as_ref()
                .map(|p| crate::backend::spirv::gemm::GemmPlan::coopmat_tile_rows(p.m))
                .unwrap_or(1)
        } else {
            1
        },
        ptx_tensor: false,
        fused_mma: false,
        fused_mma_blocks_div: 0,
        // 2026-09-17 (M2a): cooperative row kernels run 32-lane blocks —
        // the descriptor's block_threads is what the CUDA lane launches
        // with (the Vulkan lane parses the module's LocalSize). 64 here
        // made the CUDA lane run cooperative row kernels as one
        // 256-thread block stuck on row 0 (ctaid.y = 0 for the single
        // over-sized block... with gx = ceil(32/256) = 1, gy = rows but
        // every block's warps strided across row 0 only — rows 1..n
        // never written).
        block_threads: if cooperative { 32 } else { 64 },
        shared_bytes: 0,
        touched_fields: touched,
        // 2026-09-17 (M2.0): the SPIR-V producer carries no CUDA image;
        // compile.rs merges build_ptx_kernels blobs in by node name.
        ptx: Vec::new(),
        cuda_scalar_reads: None,
        block_per_workitem: false,
        geometry: DispatchGeometry::Plain,
        owner: name.clone(),
        domain: KernelDomain::Shared,
    };
    Ok(kernel)
}

/// Build the per-kernel list for emit_runner: one module per eligible node
/// (entry "main"), plus its index var and work-item count.
pub fn build_kernels(
    program: &[TopLevel],
    universe: &TypeUniverse,
    int_bits: u64,
    analysis: &crate::backend::AnalysisResults,
    reuse_map: Option<&std::collections::HashMap<String, String>>,
) -> Result<Vec<RunnerKernel>, String> {
    let mut out = Vec::new();
    // .abv is PURE GPU: every eligible body is a kernel. The Gpu/Probe/Cpu
    // decision (a .bv offload concept — it compares against a CPU lane) does
    // not apply to a standalone volume with no CPU.
    let _ = AccelDecision::Cpu;
    // 2026-10-01 (Phase 2.4, plan §7/§12 item 5): the per-node
    // strangler switch — 1 routes every eligible node through
    // `backend::gpu_lowering` (plan as decision record, identity/proofs
    // as gates); 0 is the legacy inline arm (byte-identical, default
    // until parity licenses the flip).
    let plan_lowering = crate::config_tuning::ir_lowering().spirv_plan_lowering == 1;
    let entries = &analysis.accel;
    let image_plans = &analysis.image_storage;
    let mut names: Vec<&String> = entries
        .iter()
        .filter(|(_, e)| e.shape.eligible)
        .map(|(n, _)| n)
        .collect();
    names.sort();
    for name in names {
        let e = &entries[name];
        let ctx = crate::backend::gpu_lowering::SpirvNodeCtx {
            name: name.clone(),
            shape: &e.shape,
            program,
            universe,
            kplans: image_plans.get(name).cloned().unwrap_or_default(),
            reuse_map,
            int_bits,
        };
        let kernel = if plan_lowering {
            let kp = crate::analysis::kernel_plan::KernelPlan::from_shape(
                name,
                &e.shape,
                program,
                &crate::backend::ptx::module_expr_consts(program),
                &crate::analysis::gpu_strategy::GpuHardware::SM86,
            );
            let node = crate::backend::gpu_lowering::SpirvLowering { ctx }.lower(
                &kp,
                &crate::analysis::kernel_plan::TargetProfile::spirv_vulkan(),
            )?;
            node.kernels
                .into_iter()
                .next()
                .ok_or_else(|| format!("node '{}': the SPIR-V lowering emitted no kernel", name))?
        } else {
            emit_node_kernel(&ctx, None)?
        };
        out.push(kernel);
    }
    Ok(out)
}

#[cfg(test)]
mod runner_tests {
    use super::*;
    use std::collections::HashMap;

    #[allow(dead_code)]
    fn scalar_field(name: &str, offset: u64) -> RunnerField {
        RunnerField {
            name: name.to_string(),
            offset,
            proj_offset: offset,
            elem_bytes: 8,
            count: 1,
            is_array: false,
            type_is_float: false,
        }
    }

    fn lt(lhs: &str, rhs: &str) -> Expr {
        Expr::BinaryOp(
            BinaryOpKind::Lt,
            Box::new(Expr::Identifier(lhs.to_string())),
            Box::new(Expr::Identifier(rhs.to_string())),
        )
    }

    // TEMP: 2026-08-31: regression guard for the multi-const runner
    // fast-forward repro (handoff §5.5: "N2 resolved as NB"). Verified
    // non-reproducing end-to-end; these tests pin the correct behavior.
    // Remove when the runner's const handling gains a real proof pass.
    #[test]
    fn multi_const_bounds_resolve_each_const_distinctly() {
        let fields = vec![scalar_field("i", 0), scalar_field("j", 8)];
        let mut consts: HashMap<String, Expr> = HashMap::new();
        consts.insert("NB".to_string(), Expr::Decimal(4096));
        consts.insert("N2".to_string(), Expr::Decimal(16777216));

        let mut out = String::new();
        emit_scalar_read(&lt("i", "N2"), &fields, &consts, &mut out).unwrap();
        assert!(out.contains("16777216"), "N2 misresolved: {out}");
        assert!(!out.contains("4096"), "N2 resolved as NB: {out}");

        let mut out = String::new();
        emit_scalar_read(&lt("j", "NB"), &fields, &consts, &mut out).unwrap();
        assert!(out.contains("4096"), "NB misresolved: {out}");
        assert!(!out.contains("16777216"), "NB resolved as N2: {out}");
    }

    #[test]
    fn unknown_const_is_a_named_error_not_a_wrong_value() {
        let fields = vec![scalar_field("i", 0)];
        let consts: HashMap<String, Expr> = HashMap::new();
        let mut out = String::new();
        let err = emit_scalar_read(&lt("i", "N2"), &fields, &consts, &mut out)
            .expect_err("unknown const must error");
        assert!(err.contains("N2"), "error must name the const: {err}");
    }

    #[test]
    fn indexed_host_assignments_explain_the_native_import_boundary() {
        let index = Expr::Identifier("i".into());
        let write = Statement::Assign(
            Expr::Index(
                Box::new(Expr::Identifier("a".into())),
                Box::new(index.clone()),
            ),
            index,
        );
        let mut output = String::new();
        let error = emit_host_stmt(&write, &[], &HashMap::new(), &mut output, &mut false)
            .expect_err("standalone host writes require an explicit transfer boundary");
        assert!(error.contains("host node writes array 'a'"), "{error}");
        assert!(error.contains("device buffers"), "{error}");
        assert!(error.contains("import gpu: \"./kernel.abv\""), "{error}");
        assert!(output.is_empty(), "rejected write emitted C: {output}");
    }
}

/// Emit one KERNEL scheduler node: the pre-condition gate, the geometry
/// dispatch (see `dispatch_geometry_stmt`), and the counter fast-forward
/// (the pass covers every work item, so `i = N` makes the pre false next
/// pass).
/// 2026-09-15 (Phase 4b — emergent chain fusion): dispatch the schedule's
/// ONE fused kernel at the producer's order position, or skip the absorbed
/// middle/consumer nodes. Returns true when `t` belongs to the chain
/// (handled); false lets the caller fall through to the normal path.
fn try_emit_chain_fusion(
    out: &mut String,
    t: &crate::ast::top::Transaction,
    cf: &crate::analysis::gpu_schedule::ChainFusion,
    kernels: &[RunnerKernel],
    fields: &[RunnerField],
    consts: &std::collections::HashMap<String, Expr>,
) -> Result<bool, String> {
    if t.name == cf.producer {
        let fname = format!("{}__{}_{}", cf.producer, cf.middle, cf.consumer);
        if let Some(ki) = kernels.iter().position(|k| k.name == fname) {
            emit_kernel_node(
                out,
                t,
                &kernels[ki],
                ki,
                &KernelCtx {
                    fields,
                    consts,
                    kernels,
                },
            );
            return Ok(true);
        }
        return Ok(false);
    }
    if t.name == cf.middle || t.name == cf.consumer {
        // Only skip if the fused kernel binary actually exists (PTX builds
        // it; SPIR-V does not). Without this gate the Vulkan runner silently
        // drops softmax/pv in attention_decode, producing all-zero output.
        let fname = format!("{}__{}_{}", cf.producer, cf.middle, cf.consumer);
        if kernels.iter().any(|k| k.name == fname) {
            out.push_str(&format!(
                "    // node '{}' fused into the chain kernel (skipped)\n",
                t.name
            ));
            return Ok(true);
        }
        // Fused kernel not built — fall through to normal dispatch.
    }
    Ok(false)
}

/// Read-only ambient context for the kernel-dispatch emitters (keeps the
/// per-node emitter within the parameter budget).
struct KernelCtx<'a> {
    fields: &'a [RunnerField],
    consts: &'a std::collections::HashMap<String, Expr>,
    kernels: &'a [RunnerKernel],
}

fn emit_kernel_node(
    out: &mut String,
    t: &crate::ast::top::Transaction,
    k: &RunnerKernel,
    kidx: usize,
    ctx: &KernelCtx<'_>,
) {
    let name = &t.name;
    let mut pre = String::new();
    emit_scalar_read(&t.contract.pre_condition, ctx.fields, ctx.consts, &mut pre)
        .expect("kernel pre-condition lowers");
    let mut count_c = String::new();
    emit_scalar_read(&k.count_expr, ctx.fields, ctx.consts, &mut count_c)
        .expect("kernel count lowers");
    let ci = c_ident(name);
    // 2026-09-30 (Phase 2, per-lane projections): a node may map to more
    // than one kernel (companions like a split combine) or to lane-specific
    // kernels. Group by `owner`, split by `domain`, and emit a
    // lane-conditional launch sequence. The single-Shared case — every ship
    // kernel — takes the pre-fix path below, byte-identical.
    let node_ks: Vec<(usize, &RunnerKernel)> = ctx
        .kernels
        .iter()
        .enumerate()
        .filter(|(_, x)| x.owner == *name)
        .collect();
    let multi = node_ks.len() > 1
        || node_ks
            .iter()
            .any(|(_, x)| x.domain != KernelDomain::Shared);
    if multi {
        out.push_str(&format!("    // kernel node '{}'\n", name));
        out.push_str(&format!("    if ({}) {{\n", pre));
        out.push_str(&format!(
            "      fired = 1;\n      long long n_{} = {};\n",
            ci, count_c
        ));
        out.push_str("      if (briev_accel_cuda_lane()) {\n");
        for (i, x) in node_ks
            .iter()
            .filter(|(_, x)| x.domain != KernelDomain::VulkanOnly)
        {
            out.push_str(&dispatch_geometry_stmt(x, *i, &ci));
        }
        out.push_str("      } else {\n");
        for (i, x) in node_ks
            .iter()
            .filter(|(_, x)| x.domain != KernelDomain::CudaOnly)
        {
            out.push_str(&dispatch_geometry_stmt(x, *i, &ci));
        }
        out.push_str("      }\n");
        out.push_str(&format!("      S_{} = n_{};\n", c_ident(&k.index_var), ci));
        out.push_str("    }\n");
        return;
    }
    out.push_str(&format!("    // kernel node '{}'\n", name));
    out.push_str(&format!("    if ({}) {{\n", pre));
    out.push_str(&format!(
        "      fired = 1;\n      long long n_{} = {};\n",
        ci, count_c
    ));
    // A split node's kernels are CudaOnly projections → it takes the
    // multi-kernel lane path above; every remaining single-Shared kernel
    // dispatches with its plain geometry.
    out.push_str(&dispatch_geometry_stmt(k, kidx, &ci));
    out.push_str(&format!("      S_{} = n_{};\n", c_ident(&k.index_var), ci));
    out.push_str("    }\n");
}

/// The C dispatch statement for one kernel node, by blob geometry
/// (plan 2026-08-31-gpu-next §2b + 2026-09-01-cooperative-row-kernels):
/// cooperative rows (32 lanes × rows), 2D cols×rows, or the flat 1D
/// fallback. Coverage is identical in all three; only the hardware routing
/// of the work-item id differs.
///
/// 2026-09-30 (GEMM 4096³ CUDA IMA fix, BUGS.md): a DUAL-image kernel
/// (one SPIR-V image + one PTX image in the same desc) has TWO grid
/// decodes that are not interchangeable — the PTX tensor image decodes
/// its CTA tile from `ctaid.x`/`ctaid.y` with its own tile shape, the
/// SPIR-V tensor image from the `(16·R·64)` workgroup grid. One emitted
/// launch geometry can only serve one of them; giving the cubin the
/// SPIR-V grid launched half the CTAs with zero dynamic shared memory
/// (OOB smem writes → IMA rc 700). For `ptx_tensor` kernels with a PTX
/// blob the statement splits per lane (`briev_accel_cuda_lane()`); every
/// other program emits exactly the pre-fix statement.
///
/// 2026-10-03 (declared-matmul gate catch): the "naive shares the SPIR-V
/// contract" assumption was WRONG for the GEMM family — its SPIR-V image
/// is the TILED 64×64 kernel (workgroup geometry) while the PTX image is
/// the flat naive kernel (work-item geometry); the second lane-split arm
/// below handles that pair.
fn dispatch_geometry_stmt(k: &RunnerKernel, kidx: usize, ci: &str) -> String {
    // 2026-10-01 (contract (B)): the geometry slot decides the launch
    // shape FIRST — a split partial takes the flat `n * factor` path,
    // exactly what the retired `dispatch_with_split` emitted.
    if let DispatchGeometry::Split { factor } = k.geometry {
        return format!(
            "      if (n_{ci} > 0 && !briev_accel_launch_resident({kidx}, state, n_{ci} * {factor})) {{ fprintf(stderr, \"briev: dispatch failed\\n\"); return abv_fail(BRIEV_ABV_DEVICE_ERROR); }}\n"
        );
    }
    if k.fused_mma {
        // Phase 4b mma rung: one 16-row block per 32·nwarps lanes; the count
        // expr is the WORK count (M·N); ny = count / (16·on) blocks.
        return format!(
            "      long long g_{ci} = n_{ci} / {};\n      if (n_{ci} > 0 && !briev_accel_launch_resident_2d({kidx}, state, {}, g_{ci})) {{ fprintf(stderr, \"briev: dispatch failed\\n\"); return abv_fail(BRIEV_ABV_DEVICE_ERROR); }}\n",
            k.fused_mma_blocks_div, k.block_threads
        );
    }
    if k.ptx_tensor {
        let ptx = ptx_tensor_dispatch_geometry_stmt(k, kidx, ci);
        if k.ptx.is_empty() {
            // PTX-only image (pre dual-image layout): the PTX geometry IS
            // the program's geometry — dispatch it unconditionally.
            return ptx;
        }
        // Dual image: dispatch each image's own geometry on the lane that
        // consumes it (see doc comment above). Single-image programs never
        // enter this arm. Undo: remove together with the merge in
        // compile.rs and `briev_accel_cuda_lane`.
        let spirv = spirv_dispatch_geometry_stmt(k, kidx, ci);
        return format!(
            "      if (briev_accel_cuda_lane()) {{\n{ptx}      }} else {{\n{spirv}      }}\n"
        );
    }
    // 2026-10-03 (declared-matmul gate catch, BUGS.md 2026-10-03): a
    // dual-image kernel whose PTX blob is the FLAT general family (the
    // naive GEMM: one thread per work item, r3 = ctaid·block_threads+tid)
    // and whose SPIR-V image is the TILED kernel — the tiled workgroup
    // geometry serves only Vulkan. Feeding it to the CUDA lane under-
    // launched by the tile ratio (4096³: 1024 blocks → outputs ≥ 65536
    // never written; 64³: 1 block → outputs ≥ 64). The CUDA lane launches
    // the flat image with the WORK-ITEM count (the driver's
    // gx = ceil(n / block_threads) covers every output).
    if !k.ptx.is_empty() && k.tiled {
        let spirv = spirv_dispatch_geometry_stmt(k, kidx, ci);
        return format!(
            "      if (briev_accel_cuda_lane()) {{\n        if (n_{ci} > 0 && !briev_accel_launch_resident({kidx}, state, n_{ci})) {{ fprintf(stderr, \"briev: dispatch failed\\n\"); return abv_fail(BRIEV_ABV_DEVICE_ERROR); }}\n      }} else {{\n{spirv}      }}\n"
        );
    }
    spirv_dispatch_geometry_stmt(k, kidx, ci)
}

/// The PTX tensor image's grid geometry (only for `ptx_tensor` kernels —
/// the blob carries the matching grid decode contract).
fn ptx_tensor_dispatch_geometry_stmt(k: &RunnerKernel, kidx: usize, ci: &str) -> String {
    if k.block_threads > 64 || (k.block_threads == 64 && k.shared_bytes > 0) {
        // PTX tensor multi-warp (mw/nw kernel): block_threads-thread
        // blocks. CTA tile = mw*32 rows × nw*64 cols = mw*nw*2048
        // elements. Each thread covers 64 elements. count = M*N.
        // nx = count/64 → gx = count/(64*block_threads) =
        // count/(2048*mw*nw) = correct CTA count. The kernel decodes
        // m_cta and n_cta from ctaid.x.
        // 2026-09-16 (shape strategy selector Stage 1): a 2-warp mw
        // kernel is block_threads=64 WITH shared smem — distinguished
        // from the S3b single-warp warp-tile (also 64-thread blocks,
        // but shared_bytes=0) so the mw grid math applies.
        return format!(
            "      if (n_{ci} > 0 && !briev_accel_launch_resident_2d({kidx}, state, n_{ci} / 64, 1)) {{ fprintf(stderr, \"briev: dispatch failed\\n\"); return abv_fail(BRIEV_ABV_DEVICE_ERROR); }}\n"
        );
    }
    // PTX tensor warp-tile (S3b): one 32×16 C tile per 32-lane block,
    // decoded from ctaid.y. count = M*N work items (the counter
    // fast-forward), blocks = count/(32*16). nx=32 → the driver's
    // launch_dev2d dispatches exactly ny blocks.
    format!(
        "      if (n_{ci} > 0 && !briev_accel_launch_resident_2d({kidx}, state, 32, n_{ci} / (32 * 16))) {{ fprintf(stderr, \"briev: dispatch failed\\n\"); return abv_fail(BRIEV_ABV_DEVICE_ERROR); }}\n"
    )
}

/// The SPIR-V image's grid geometry (the pre-fix dispatch statement —
/// also the CUDA-lane statement for dual-image kernels whose PTX blob
/// shares this contract: naive, reductions, cooperative rows).
fn spirv_dispatch_geometry_stmt(k: &RunnerKernel, kidx: usize, ci: &str) -> String {
    if k.tensor {
        // Tensor GEMM (R 16-row strips × 64 cols per workgroup, R =
        // k.tensor_tile_rows — the SAME clamp the kernel emitter used):
        // workgroups = (M/(16R)) * (N/64) = n / (16R*64), items =
        // workgroups * 32 (the driver divides nx by local_x = 32).
        // 2026-09-02: this was the v1 16×16-tile formula (n/(16*16)) —
        // 4× over-dispatch; the extra workgroups decoded out-of-range
        // tiles and smeared garbage over correct tiles' outputs — the
        // tensor tier's "zero/garbage y" device symptom. Undo: restore
        // (16 * 16).
        let r = k.tensor_tile_rows;
        return format!(
            "      long long w_{ci} = (n_{ci} / (16 * {r} * 64)) * 32;\n      if (w_{ci} > 0 && !briev_accel_launch_resident({kidx}, state, w_{ci})) {{ fprintf(stderr, \"briev: dispatch failed\\n\"); return abv_fail(BRIEV_ABV_DEVICE_ERROR); }}\n"
        );
    }
    if k.tiled {
        // Tiled GEMM (16×16 lanes, 64×64 outputs per workgroup):
        // workgroups = items / (64*64), and the launch items must be
        // workgroups × the kernel's LocalSize.x — the driver dispatches
        // ceil(items / LocalSize.x) workgroups with LocalSize.x parsed
        // from the blob (gemm::THREADS² = 256; kernel.rs emits
        // THREADS×THREADS for this tier). 2026-10-04 FIX: the old `* 16`
        // encoded a long-gone LocalSize.x of 16 — every naive-tier shape
        // under-dispatched 16× (64³: 1 of 16 workgroups; the rest of the
        // output never written). The tensor tier (n ≥ ~256) never
        // touches this arm, which is why the matrix missed it until the
        // small-N sweep (BUGS.md, the small-N entry).
        let local_x = gemm::THREADS * gemm::THREADS;
        return format!(
            "      long long g_{ci} = (n_{ci} / (64 * 64)) * {local_x};\n      if (g_{ci} > 0 && !briev_accel_launch_resident({kidx}, state, g_{ci})) {{ fprintf(stderr, \"briev: dispatch failed\\n\"); return abv_fail(BRIEV_ABV_DEVICE_ERROR); }}\n"
        );
    }
    if k.cooperative {
        // One 32-lane workgroup per row. The driver's 2D launch takes
        // (nx = x work items, ny = workgroup rows) and dispatches
        // ceil(nx/local_x) * ny workgroups — with the kernel's LocalSize 32
        // and nx = 32 that is exactly ny = n one-per-row workgroups.
        // 2026-09-01: was `(n + 31) / 32` rows, which launched 32x too few
        // workgroups under the local_x-divided geometry (128 of 4096 rows).
        return format!(
            "      if (n_{ci} > 0 && !briev_accel_launch_resident_2d({}, state, 32, n_{ci})) {{ fprintf(stderr, \"briev: dispatch failed\\n\"); return abv_fail(BRIEV_ABV_DEVICE_ERROR); }}\n",
            kidx
        );
    }
    if let Some(cols) = k.work_cols {
        return format!(
            "      long long rows_{ci} = (n_{ci} + {cols} - 1) / {cols};\n      if (n_{ci} > 0 && !briev_accel_launch_resident_2d({}, state, {cols}, rows_{ci})) {{ fprintf(stderr, \"briev: dispatch failed\\n\"); return abv_fail(BRIEV_ABV_DEVICE_ERROR); }}\n",
            kidx
        );
    }
    // 2026-09-18 (P1 lane-coverage fix): lane-mapped reduction kernels
    // treat each block as one work item (w = ctaid.x, all64 threads
    // compute redundantly).  The dispatch sends the WORK-ITEM count (n);
    // the CUDA driver multiplies by block_threads internally when
    // block_per_workitem is set in the desc (Vulkan/SPIR-V ignores it —
    // serial semantics, each thread = one work item).
    format!(
        "      if (n_{ci} > 0 && !briev_accel_launch_resident({kidx}, state, n_{ci})) {{ fprintf(stderr, \"briev: dispatch failed\\n\"); return abv_fail(BRIEV_ABV_DEVICE_ERROR); }}\n"
    )
}

/// The in-process run program (plan gpu-backend-hardening Track A): what
/// `brievc run` needs to drive the GPU runtime — kernels, the projection
/// field table, and per-node dispatch geometry — with no C generation.
pub struct RunProgram {
    pub fields: Vec<RunnerField>,
    pub state_bytes: u64,
    pub kernels: Vec<RunKernel>,
    /// 2026-09-15 (Phase 3): the program's device projection extent —
    /// every allocation sizes to this so a kernel's full SSBO struct fits.
    pub program_bytes: u64,
    /// 2026-09-15 (Phase 3): input array names (first-use txn reads them) —
    /// the program-level seed table.
    pub seed_fields: Vec<String>,
}

pub struct RunKernel {
    pub name: String,
    pub spirv: Vec<u8>,
    /// 2026-11-08 (Stage F): OpenCL-flavored image for Level Zero/NEO.
    pub opencl_spirv: Vec<u8>,
    /// The counter's HOST offset in the state (the node's index-var field).
    pub counter_offset: u64,
    /// The node's work-item bound (const-folded count).
    pub count: i64,
    pub dispatch: RunDispatch,
    /// 2026-09-15 (Phase 3): this kernel's touched field names — its
    /// per-kernel `BrievField` table (no foreign field packed).
    pub touched_fields: Vec<String>,
    /// CUDA block thread count (0 = driver default 64) and dynamic
    /// shared-memory bytes (0 = none) — mirrored from RunnerKernel so the
    /// Track A desc never carries garbage for the C tail fields.
    pub block_threads: u32,
    pub shared_bytes: u32,
    /// 2026-09-18 (P1 lane-coverage fix): block-per-workitem dispatch
    /// multiplier — the RunDispatch count is multiplied by block_threads
    /// at dispatch time when true.
    pub block_per_workitem: bool,
}

pub enum RunDispatch {
    /// 1D items: flat, tiled (n/4096·16), tensor (n/256·32).
    Items(u64),
    /// 2D cooperative row kernels: nx = 32 lanes, ny = rows.
    Coop { rows: u64 },
    /// 2D column kernels: nx = cols items, ny = row groups.
    Cols { cols: u64, rows: u64 },
}

/// Const-fold a count expression to an integer (module consts only).
pub fn eval_count(expr: &Expr, consts: &HashMap<String, i64>) -> Option<i64> {
    match expr {
        Expr::Decimal(d) => i64::try_from(*d).ok(),
        Expr::Identifier(name) => consts.get(name).copied(),
        Expr::BinaryOp(kind, l, r) => {
            let (a, b) = (eval_count(l, consts)?, eval_count(r, consts)?);
            match kind {
                crate::ast::BinaryOpKind::Add => a.checked_add(b),
                crate::ast::BinaryOpKind::Sub => a.checked_sub(b),
                crate::ast::BinaryOpKind::Mul => a.checked_mul(b),
                crate::ast::BinaryOpKind::Div if b != 0 => a.checked_div(b),
                _ => None,
            }
        }
        _ => None,
    }
}

/// Build the run program from the analyzed .abv items. Mirrors
/// dispatch_geometry_stmt + emit_runner's field table EXACTLY — one source
/// of truth shared with the C runner via the same layout/geometry inputs.
pub fn prepare_run(
    items: &[TopLevel],
    universe: &TypeUniverse,
    int_bits: u64,
    kernels: &[RunnerKernel],
    schedule: Option<&crate::analysis::gpu_schedule::GpuSchedule>,
) -> Result<RunProgram, String> {
    // Phase 3 gating: default off until per-kernel field packing lands.
    let reuse_map = gated_reuse_map(schedule);
    let layout = ssbo_layout(
        items,
        universe,
        int_bits,
        &kernels
            .iter()
            .map(|k| (k.name.clone(), k.image_plans.clone()))
            .collect(),
        reuse_map.as_ref(),
    )?;
    let fields = layout.fields;

    // Module consts (name -> literal) for count folding.
    let mut consts: HashMap<String, i64> = HashMap::new();
    for item in items {
        if let TopLevel::Constant(c) = item {
            if let Expr::Decimal(d) = &c.expr {
                consts.insert(c.name.clone(), *d);
            }
        }
    }

    let mut run_kernels = Vec::new();
    for k in kernels {
        let count = eval_count(&k.count_expr, &consts)
            .ok_or_else(|| format!("node '{}': count is not a compile-time integer", k.name))?;
        // The counter is the node's index-var state field.
        let counter_offset = fields
            .iter()
            .find(|f| f.name == k.index_var)
            .map(|f| f.offset)
            .ok_or_else(|| {
                format!(
                    "node '{}': counter field '{}' not in state",
                    k.name, k.index_var
                )
            })?;

        // 2026-11-17 (PTL): these two formulas must mirror
        // `spirv_dispatch_geometry_stmt` EXACTLY, or `brievc run` measures a
        // different launch than the artifact ships. They did not: the tensor lane
        // launched `count/8` items where the emitter passes `count/128` (16x the
        // workgroups), and the tiled lane launched `count/256` where the emitter
        // passes `count/16` (16x too few — only 1/16 of the output written). Both
        // were calibrated against a runtime that mis-read `LocalSize.x` as the
        // whole workgroup size; that parse is fixed, so the mirror is literal.
        let dispatch = if k.tensor {
            let r = k.tensor_tile_rows.max(1) as u64;
            RunDispatch::Items((count as u64 / (16 * r * 64)).max(1) * 32)
        } else if k.tiled {
            let local = (gemm::THREADS * gemm::THREADS) as u64;
            RunDispatch::Items((count as u64 / (64 * 64)).max(1) * local)
        } else if k.cooperative {
            RunDispatch::Coop { rows: count as u64 }
        } else if let Some(cols) = k.work_cols {
            let rows = (count as u64 + cols - 1) / cols;
            RunDispatch::Cols { cols, rows }
        } else {
            RunDispatch::Items(count as u64)
        };

        run_kernels.push(RunKernel {
            name: k.name.clone(),
            spirv: k.spirv.clone(),
            opencl_spirv: k.opencl_spirv.clone(),
            counter_offset,
            count,
            dispatch,
            touched_fields: k.touched_fields.clone(),
            block_threads: k.block_threads,
            shared_bytes: k.shared_bytes,
            block_per_workitem: k.block_per_workitem,
        });
    }

    // 2026-09-15: order the run kernels by the schedule's producer-before-
    // consumer topo order (the C runner dispatches this order; Track A must
    // mirror it — name order is wrong for a dependency chain). Kernels not in
    // the schedule keep declaration order at the end.
    if let Some(s) = schedule {
        let pos: std::collections::HashMap<&str, usize> = s
            .order
            .iter()
            .enumerate()
            .map(|(i, n)| (n.as_str(), i))
            .collect();
        run_kernels.sort_by_key(|rk| pos.get(rk.name.as_str()).copied().unwrap_or(usize::MAX));
    }

    let seed = seed_field_names(schedule, &fields);
    Ok(RunProgram {
        fields,
        state_bytes: layout.state_bytes,
        kernels: run_kernels,
        program_bytes: layout.program_bytes,
        seed_fields: seed,
    })
}

#[cfg(test)]
mod dispatch_tests {
    use super::*;

    fn kernel(overrides: &mut dyn FnMut(&mut RunnerKernel)) -> RunnerKernel {
        let mut k = RunnerKernel {
            name: "gemm".to_string(),
            spirv: vec![0x03, 0x02, 0x23, 0x07],
            opencl_spirv: Vec::new(),
            image_plans: Vec::new(),
            index_var: "i".to_string(),
            count_expr: Expr::Decimal(16777216),
            work_cols: None,
            cooperative: false,
            tiled: false,
            tensor: false,
            tensor_tile_rows: 1,
            ptx_tensor: false,
            fused_mma: false,
            fused_mma_blocks_div: 0,
            block_threads: 64,
            shared_bytes: 0,
            touched_fields: Vec::new(),
            ptx: Vec::new(),
            cuda_scalar_reads: None,
            block_per_workitem: false,
            geometry: DispatchGeometry::Plain,
            owner: "k".into(),
            domain: KernelDomain::Shared,
        };
        overrides(&mut k);
        k
    }

    #[test]
    fn readback_uses_node_writes_for_ordinary_kernels() {
        use crate::analysis::gpu_schedule::{Fusion, GpuSchedule};

        let mut k = kernel(&mut |k| k.owner = k.name.clone());
        let mut schedule = GpuSchedule {
            writes: vec![(k.name.clone(), vec!["out".into()])],
            ..GpuSchedule::default()
        };
        let writes = runner_write_set(&k, &[], Some(&schedule)).unwrap();
        assert_eq!(writes, ["out"]);
        assert!(runner_write_set(&k, &[], None).is_none());

        schedule.fusions.push(Fusion {
            producer: k.name.clone(),
            consumer: "scale".into(),
            scale: 2.0,
            out_field: "scaled".into(),
            in_field: "out".into(),
        });
        assert!(runner_write_set(&k, &[], Some(&schedule)).is_none());

        schedule.fusions.clear();
        k.owner = "split_producer".into();
        assert!(runner_write_set(&k, &[], Some(&schedule)).is_none());
    }

    /// 2026-09-30 (GEMM 4096³ CUDA IMA fix): a dual-image tensor kernel
    /// MUST dispatch each image's own geometry on the lane that consumes
    /// it — CUDA arm = PTX mw grid (nx = n/64), SPIR-V arm = the (16·R·64)
    /// workgroup grid. One geometry for both = the cubin IMA.
    #[test]
    fn dual_image_tensor_splits_per_lane() {
        let k = kernel(&mut |k| {
            k.ptx = vec![0x7f, 0x45, 0x4c, 0x46];
            k.ptx_tensor = true;
            k.tensor = true;
            k.tensor_tile_rows = 4;
            k.block_threads = 256;
            k.shared_bytes = 12288;
        });
        let s = dispatch_geometry_stmt(&k, 0, "gemm");
        assert!(
            s.contains("if (briev_accel_cuda_lane()) {"),
            "dual-image tensor must split per lane: {s}"
        );
        assert!(
            s.contains("n_gemm / 64, 1)"),
            "CUDA arm must be the PTX mw grid: {s}"
        );
        assert!(
            s.contains("w_gemm = (n_gemm / (16 * 4 * 64)) * 32"),
            "SPIR-V arm must be the tensor workgroup grid: {s}"
        );
        let cuda_at = s.find("briev_accel_cuda_lane").expect("lane query");
        let spirv_at = s.find("} else {").expect("else arm");
        assert!(cuda_at < spirv_at, "PTX arm must precede the else: {s}");
    }

    /// SPIR-V-only tensor: pre-fix statement, no lane query (byte-identical
    /// to the pre-2026-09-30 dispatch).
    #[test]
    fn spirv_only_tensor_emits_pre_fix_statement() {
        let k = kernel(&mut |k| {
            k.tensor = true;
            k.tensor_tile_rows = 4;
            k.block_threads = 32;
        });
        let s = dispatch_geometry_stmt(&k, 0, "gemm");
        assert!(!s.contains("briev_accel_cuda_lane"), "no split: {s}");
        assert!(s.contains("w_gemm = (n_gemm / (16 * 4 * 64)) * 32"), "{s}");
    }

    /// Dual-image non-tensor (naive GEMM, reductions): both blobs share the
    /// flat contract — today's verified behavior, no lane query.
    #[test]
    fn dual_image_naive_keeps_single_flat_dispatch() {
        let k = kernel(&mut |k| {
            k.ptx = vec![0x7f, 0x45];
            k.block_threads = 64;
        });
        let s = dispatch_geometry_stmt(&k, 0, "gemm");
        assert!(!s.contains("briev_accel_cuda_lane"), "flat is shared: {s}");
        assert!(
            s.contains("briev_accel_launch_resident(0, state, n_gemm)"),
            "{s}"
        );
    }

    /// PTX-only layout (pre dual-image): the PTX geometry is dispatched
    /// unconditionally — preserves the pre-merge S3b/mw behavior.
    #[test]
    fn ptx_only_legacy_dispatches_ptx_geometry() {
        let k = kernel(&mut |k| {
            k.ptx_tensor = true;
            k.tensor = true;
            k.block_threads = 256;
            k.shared_bytes = 8192;
        });
        let s = dispatch_geometry_stmt(&k, 0, "gemm");
        assert!(!s.contains("briev_accel_cuda_lane"), "no split: {s}");
        assert!(s.contains("n_gemm / 64, 1)"), "PTX geometry: {s}");
    }

    /// S3b single-warp ptx arm (64 threads, no dynamic smem) vs mw arm.
    #[test]
    fn s3b_ptx_arm_dispatches_warp_tile_grid() {
        let k = kernel(&mut |k| {
            k.ptx = vec![0x7f];
            k.ptx_tensor = true;
            k.tensor = true;
            k.block_threads = 64;
            k.shared_bytes = 0;
        });
        let s = dispatch_geometry_stmt(&k, 0, "gemm");
        assert!(s.contains("state, 32, n_gemm / (32 * 16))"), "S3b arm: {s}");
        assert!(s.contains("briev_accel_cuda_lane"), "split: {s}");
    }
}
