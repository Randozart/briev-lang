//===----------------------------------------------------------------------===//
//
// Briev — the Briev programming language compiler.
//
// Copyright (c) 2026 Randy Smits-Schreuder Goedheijt <randozart@gmail.com>
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.
//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//
//===----------------------------------------------------------------------===//
//! PTX backend — Briev-owned CUDA codegen (plan 2026-09-08-ptx-tier-execution).
//!
//! S2a scope (this module today): GEMM-shaped `.abv` kernels only — the
//! plan's risk gate ("GEMM family ONLY until S5 passes"). Each kernel is a
//! naive per-element GEMM in PTX text; the blob rides the SAME
//! `RunnerKernel` shape the SPIR-V runner consumes (the blob is opaque to
//! the runtime — the CUDA driver JITs it via cuModuleLoadData). The emitter
//! hardcodes the device projection offsets from `ssbo_layout` — the ONE
//! layout rule — so the kernel and the runner's field table can never
//! drift (the SPIR-V backend's invariant, reused here).
//!
//! Not yet: cp.async multi-stage (S3b+), multi-warp CTA, register blocking
//! (S3b+ occupancy rungs), non-GEMM kernels. Each arrives as a first-class
//! emitter arm with tests.

use crate::ast::{Expr, Statement, TopLevel, Type};
use crate::backend::gpu_lowering::{GemmNodeCtx, GeneralNodeCtx, GpuLowering};
use crate::backend::spirv::gemm::GemmPlan;
use crate::backend::spirv::runner::RunnerKernel;
use crate::casting::graph::SpirvShape;
use crate::type_universe::TypeUniverse;

pub mod pipeline;
pub mod tensor;

/// 2026-09-14 (gpu_schedule S5-lite): the general elementwise PTX kernel
/// emitter — non-GEMM eligible nodes (the row-ops between GEMMs in an
/// attention-decode graph). See general.rs.
pub mod general;
mod integer;

/// PTX entry point name — the CUDA driver's `create_kernel` resolves "main"
/// (`cuModuleGetFunction`). Must never drift from `briev_dev_cuda.c`.
const ENTRY: &str = "main";

/// Naive GEMM PTX: work item `i` computes `y[i] = sum_k a[m*K+k] * b[k*N+n]`
/// with `m = i/N`, `n = i%N`. Flat 1D grid (block 64, grid ceil(items/64))
/// — the runner's `dispatch_geometry_stmt` flat form. `a_off`/`b_off`/`y_off`
/// are the DEVICE projection offsets (from `ssbo_layout`); `elem_bytes` is
/// the array element size (4 = f32 — the only S2a operand).
fn naive_gemm_ptx(
    m: i64,
    n: i64,
    k: i64,
    elem_bytes: u32,
    a_off: u64,
    b_off: u64,
    y_off: u64,
    epilogue_scale: Option<f64>,
) -> String {
    let items = m * n;
    let mut out = String::new();
    out.push_str(".version 8.0\n.target sm_86\n.address_size 64\n\n");
    out.push_str(&format!(
        ".visible .entry {} (.param .b64 proj_param)\n{{\n",
        ENTRY
    ));
    out.push_str("    .reg .u64  %rd1, %rd2, %rd3, %rd4, %rd5, %rd6;\n");
    out.push_str("    .reg .u32  %r1, %r2, %r3, %r4, %r5, %r6, %r7;\n");
    out.push_str("    .reg .f32  %f1, %f2, %f3, %f4;\n");
    out.push_str("    .reg .pred %p1, %p2;\n");
    out.push_str("    ld.param.u64 %rd1, [proj_param];\n");
    out.push_str("    mov.u32 %r1, %ctaid.x;\n");
    out.push_str("    mov.u32 %r2, %tid.x;\n");
    out.push_str("    mul.lo.u32 %r3, %r1, 64;\n");
    out.push_str("    add.u32 %r3, %r3, %r2;\n"); // i
    out.push_str(&format!("    setp.ge.u32 %p1, %r3, {};\n", items));
    out.push_str("    @%p1 ret;\n");
    out.push_str(&format!("    div.u32 %r4, %r3, {};\n", n)); // m
    out.push_str(&format!("    rem.u32 %r5, %r3, {};\n", n)); // n
    out.push_str("    mov.f32 %f1, 0f00000000;\n"); // acc = 0
    out.push_str("    mov.u32 %r6, 0;\n"); // k
    out.push_str(&format!("    add.u64 %rd2, %rd1, {};\n", a_off));
    out.push_str(&format!("    add.u64 %rd3, %rd1, {};\n", b_off));
    out.push_str(&format!("    add.u64 %rd4, %rd1, {};\n", y_off));
    out.push_str("LOOP:\n");
    out.push_str(&format!("    setp.ge.u32 %p2, %r6, {};\n", k));
    out.push_str("    @%p2 bra EXIT;\n");
    // a[m*K + k]
    out.push_str(&format!("    mul.lo.u32 %r7, %r4, {};\n", k));
    out.push_str("    add.u32 %r7, %r7, %r6;\n");
    out.push_str(&format!("    mul.wide.u32 %rd5, %r7, {};\n", elem_bytes));
    out.push_str("    add.u64 %rd6, %rd2, %rd5;\n");
    out.push_str("    ld.global.f32 %f2, [%rd6];\n");
    // b[k*N + n]
    out.push_str(&format!("    mul.lo.u32 %r7, %r6, {};\n", n));
    out.push_str("    add.u32 %r7, %r7, %r5;\n");
    out.push_str(&format!("    mul.wide.u32 %rd5, %r7, {};\n", elem_bytes));
    out.push_str("    add.u64 %rd6, %rd3, %rd5;\n");
    out.push_str("    ld.global.f32 %f3, [%rd6];\n");
    out.push_str("    mul.f32 %f4, %f2, %f3;\n");
    out.push_str("    add.f32 %f1, %f1, %f4;\n");
    out.push_str("    add.u32 %r6, %r6, 1;\n");
    out.push_str("    bra.uni LOOP;\n");
    out.push_str("EXIT:\n");
    // y[i] = acc  (2026-09-14 gpu_schedule Phase 4a: an epilogue-fused
    // consumer scale multiplies the accumulator before the store — the
    // consumer kernel is dropped and writes directly to its output field).
    if let Some(s) = epilogue_scale {
        out.push_str(&format!("    mul.f32 %f1, %f1, {:e};\n", s));
    }
    out.push_str(&format!("    mul.wide.u32 %rd5, %r3, {};\n", elem_bytes));
    out.push_str("    add.u64 %rd6, %rd4, %rd5;\n");
    out.push_str("    st.global.f32 [%rd6], %f1;\n");
    out.push_str("    ret;\n}\n");
    out
}

/// Select multi-warp CTA dimensions (mw, nw) for the mw kernel.
/// CTA tile = (mw*32) × (nw*64), block_threads = mw*nw*32 (max 256).
/// Register budget: the mw kernel compiles to 128 regs natural, 0 spills
/// (2026-09-10 ptxas 13.3, after the per-mh/per-g compute scheduling trim).
/// 128 × 256 = 32,768, so TWO 8-warp CTAs co-reside per SM — measured
/// 2026-09-10 @4096³: (2,4)@256T 18.4 vs (4,4)@512T 16.2 TFLOP/s. A single
/// 512-thread CTA (128 × 512 = the full register file, 1 CTA/SM) has half
/// the cp.async streams and loses. History: the original 512 cap assumed
/// 108 regs; -maxrregcount=108 cubins fault IMA at runtime (ptxas 12.8 AND
/// 13.3) — never ship capped-register cubins, verify with ptxas -v.
/// Also: nw must divide 8, mw must divide 16 (for per_a/per_b integer
/// division in the kernel). Prefers wider nw (B reuse) then scales mw
/// (A reuse).
/// The PTX tensor tier's warp shape (mhr = 16-row blocks per warp).
/// Single source of truth: the dispatch and every dump-test artifact read
/// this — an A/B that edits one and benches the other measures nothing
/// (BUGS.md 2026-09-12). f16acc uses the 64x32 A-sharing warp (mhr=4):
/// per_a=4 fires the 16B .cg A rung, B loads drop 16x -> 4x per kstep
/// (+2.9 TF at 4096^3, 4/4 rounds). f32 keeps the 32x64 warp its serial
/// schedule was tuned at (mh4 A/B pending).
pub(crate) fn ptx_warp_mh(f16_acc: bool) -> usize {
    if f16_acc { 4 } else { 2 }
}

/// E4c (2026-09-13) growth-order policy: at mhr>=4 the A-sharing warp
/// (64x32, B loaded 4x per kstep) measures nw-heavy CTAs decisively above
/// mw-heavy at equal thread count — (2,4)@256T beats (4,2)@256T 35.3 vs
/// 31.0 TFLOP/s (4096^3 f16acc, interleaved A/B x3) and beats the old
/// (4,4)@512T 34.5 by +2.3% (also +12.5% at 2048^3, +6% at 8192^3,
/// same-window). Warps stacked along N replicate A-fragment reads; mhr=2
/// keeps the mw-first order so the f32 (4,2)@256T landing is
/// byte-identical. Undo: return [(2,2),(2,1),(1,2)] unconditionally.
fn walk_order(mhr: usize) -> [(usize, usize); 3] {
    if mhr >= 4 {
        [(2, 2), (1, 2), (2, 1)]
    } else {
        [(2, 2), (2, 1), (1, 2)]
    }
}

fn select_mw_nw(m: i64, n: i64, thread_cap: usize, mhr: usize) -> (usize, usize) {
    // mhr scales the warp's 16-row block count (warp_mh): the CTA tile is
    // (16*mhr*mw) rows x (8*gr*nw) cols with gr = 16/mhr, so the aspect of
    // the divisibility guards follows the warp shape. mhr=2 keeps the
    // historical 32-row/64-col guards byte-for-byte.
    let gr = 16 / mhr;
    let mut mw: usize = 1;
    let mut nw: usize = 1;
    loop {
        let mut grew = false;
        // 2026-09-11: double both axes first, then the aspect-preferred
        // axis (see walk_order). The old (1,2)-first walk ran nw to its
        // cap and never reached the balanced (4,4) — shipping (2,8)@512T
        // at 16.4 TFLOP/s where (4,4) measures 21.0 (4096^3 f16acc,
        // three interleaved reps).
        for (dm, dn) in walk_order(mhr) {
            let (tm, tn) = (mw * dm, nw * dn);
            if tm <= 16
                && tn <= 8
                && m % ((tm * 16 * mhr) as i64) == 0
                && n % ((tn * 8 * gr) as i64) == 0
                && tm * tn * 32 <= thread_cap
            {
                mw = tm;
                nw = tn;
                grew = true;
                break;
            }
        }
        if !grew {
            break;
        }
    }
    (mw, nw)
}

/// 2026-09-16 (shape strategy selector Stage 1): map the cost model's
/// strategy back onto the tensor-GEMM (mw, nw, stages) so the dispatch is
/// analysis-driven, not hardcoded. The model picks the CTA tile (tile_m,
/// tile_n) and stages; the emitter wants (mw, nw) warp-grid + warp_mh.
/// Returns None when the strategy doesn't map to the tensor tier (falls
/// back to the legacy select_mw_nw).
fn strategy_to_mwnw(
    s: &crate::analysis::gpu_strategy::Strategy,
    warp_mh: usize,
    m: i64,
    n: i64,
    thread_cap: usize,
) -> Option<(usize, usize, usize)> {
    let gr = 16 / warp_mh;
    let tile_m = (16 * warp_mh) as u64;
    let tile_n = (8 * gr) as u64;
    if s.tile_m % tile_m != 0 || s.tile_n % tile_n != 0 {
        return None;
    }
    let mw = (s.tile_m / tile_m) as usize;
    let nw = (s.tile_n / tile_n) as usize;
    if mw == 0 || nw == 0 || mw * nw * 32 > thread_cap {
        return None;
    }
    if m % ((mw * 16 * warp_mh) as i64) != 0 || n % ((nw * 8 * gr) as i64) != 0 {
        return None;
    }
    Some((mw, nw, s.stages as usize))
}

/// Resolve the effective tensor-GEMM pipeline depth.
///
/// 2026-09-30 (stage-5 5b): the 2026-09-16 shape-strategy model returns its
/// own `stages`, which used to override an EXPLICIT `ptx_tensor_stages`
/// silently — the knob went inert at every shape the model maps (e.g. 4096³,
/// where it always chose 3). `set_ir_lowering_from_dir` documents the
/// opposite contract: "a silently ignored override would compile with the
/// wrong tier and poison every measurement downstream". An explicit nonzero
/// config now wins; the auto default (0) still defers to the model, keeping
/// ship behavior byte-identical.
fn resolve_eff_stages(
    config_stages: u32,
    strategy_stages: usize,
    config_or_auto_stages: usize,
) -> usize {
    if config_stages != 0 {
        config_or_auto_stages
    } else {
        strategy_stages
    }
}

/// Build the PTX kernel set for an `.abv` — one kernel per eligible accel
/// entry. GEMM-shaped entries lower to the naive PTX kernel; anything else
/// is a hard error (the S2a surface gate — GEMM family ONLY until S5).

/// 2026-09-11 (cubin shipping): compile PTX text to cubin bytes through
/// offline ptxas — the driver JIT is bypassed entirely (it ignores
/// CU_JIT_MAX_REGISTERS: 166 regs vs the requested 128 → 1 CTA/SM, −27%;
/// rejects the `.maxnreg` directive text; and its internal compiler state
/// wedges after fault storms). The PTX carries its own `.maxnreg`
/// contract; ptxas honors it, so no extra flags. Returns None when ptxas
/// is unavailable or fails — the caller ships PTX text and the runtime
/// JITs (historical path).
///
/// 2026-10-01 (BUGS.md): the workdir is unique per call — concurrent
/// callers previously shared `{pid}/kernel.ptx`, so one call's
/// `remove_dir_all` deleted another's in-flight input (spurious ptxas
/// failure → text fallback) and ptxas could pair input A with output B.
/// The (pid, call-sequence) pair makes the race impossible; production
/// compiles are single-call, but the suite builds in parallel threads.
fn cubin_workdir(pid: u32, seq: u64) -> std::path::PathBuf {
    std::env::temp_dir().join(format!("briev-ptx-{}-{}", pid, seq))
}

pub(crate) fn compile_cubin(ptx: &str, maxnreg: u32) -> Option<Vec<u8>> {
    assemble_cubin(ptx, maxnreg).ok().flatten()
}

fn ptxas_candidates() -> Vec<std::path::PathBuf> {
    let mut candidates: Vec<std::path::PathBuf> = Vec::new();
    if let Ok(p) = std::env::var("TRITON_PTXAS") {
        candidates.push(std::path::PathBuf::from(p));
    }
    candidates.push(std::path::PathBuf::from("ptxas"));
    candidates.push(std::path::PathBuf::from("/opt/cuda/bin/ptxas"));
    if let Ok(home) = std::env::var("HOME") {
        // Any installed python's triton backend (the benchmark toolchain's
        // ptxas — 12.8 validated alongside 13.3).
        if let Ok(entries) = std::fs::read_dir(format!("{home}/.local/lib")) {
            for e in entries.flatten() {
                let c = e
                    .path()
                    .join("site-packages/triton/backends/nvidia/bin/ptxas");
                if c.exists() {
                    candidates.push(c);
                }
            }
        }
    }

    candidates
}

/// Authored variants use the assembler diagnostic when a tool is available.
/// A machine with no assembler can still package PTX for the driver JIT.
pub(crate) fn assemble_cubin(ptx: &str, maxnreg: u32) -> Result<Option<Vec<u8>>, String> {
    use std::process::Command;
    static CUBIN_CALL_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = CUBIN_CALL_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = cubin_workdir(std::process::id(), seq);
    std::fs::create_dir_all(&dir).map_err(|e| format!("cannot create PTX workspace: {e}"))?;
    let in_path = dir.join("kernel.ptx");
    let out_path = dir.join("kernel.cubin");
    if let Err(e) = std::fs::write(&in_path, ptx) {
        let _ = std::fs::remove_dir_all(&dir);
        return Err(format!("cannot stage PTX: {e}"));
    }
    // BRIEV_DEBUG_PTX=<dir>: keep every emitted kernel PTX for inspection.
    if let Ok(dst) = std::env::var("BRIEV_DEBUG_PTX") {
        let _ = std::fs::create_dir_all(&dst);
        let _ = std::fs::copy(
            &in_path,
            format!("{}/kernel_{}_{}.ptx", dst, std::process::id(), seq),
        );
    }

    let mut cubin = None;
    let mut first_error = None;
    for ptxas in ptxas_candidates() {
        let nreg = format!("{maxnreg}");
        let out = Command::new(&ptxas)
            .args([
                "-arch",
                "sm_86",
                "-maxrregcount",
                &nreg,
                &in_path.to_string_lossy(),
                "-o",
                &out_path.to_string_lossy(),
            ])
            .output();
        let Ok(out) = out else { continue };
        if !out.status.success() {
            first_error.get_or_insert_with(|| {
                format!(
                    "{} rejected sm_86 PTX: {}",
                    ptxas.display(),
                    String::from_utf8_lossy(&out.stderr).trim()
                )
            });
            continue;
        }
        if let Ok(bytes) = std::fs::read(&out_path) {
            // A cubin is an ELF image; anything else is not a blob the
            // runtime can load.
            if bytes.len() > 4 && bytes[0..4] == [0x7f, b'E', b'L', b'F'] {
                cubin = Some(bytes);
                break;
            }
        }
        first_error.get_or_insert_with(|| format!("{} did not emit a cubin", ptxas.display()));
    }
    let _ = std::fs::remove_dir_all(&dir);
    match (cubin, first_error) {
        (None, Some(error)) => Err(error),
        (cubin, _) => Ok(cubin),
    }
}

/// Module consts (literals only) for the general-kernel emitter and count
/// folding — the same rule the runner's emitter uses.
/// Cooperative reduction PTX (2026-09-17, M2a increment 3): the dedicated
/// 32-lane kernels for the row softmax and the row dot — the CUDA-lane
/// twins of the SPIR-V cooperative lowerings. Gate failures (non-literal
/// length, %32 != 0, gridDim.y overflow) are HARD errors: the SPIR-V router
/// (is_cooperative_shape) claims these shapes and its own gates reject the
/// same inputs, so a silent fall-through would pair a row-per-thread CUDA
/// image with cooperative dispatch — the gemv rows-32+ bug. Returns None
pub fn module_expr_consts(program: &[TopLevel]) -> std::collections::HashMap<String, Expr> {
    let mut m = std::collections::HashMap::new();
    for item in program {
        if let TopLevel::Constant(c) = item {
            if matches!(c.expr, Expr::Decimal(_) | Expr::Float(_)) {
                m.insert(c.name.clone(), c.expr.clone());
            }
        }
    }
    m
}

/// 2026-09-14 (Matrix type plan): field name → type, from the program's
/// `let` declarations — used to validate GEMM shapes against Matrix types.
fn field_type_map(program: &[TopLevel]) -> std::collections::HashMap<String, Type> {
    program
        .iter()
        .filter_map(|tl| {
            if let TopLevel::Statement(stmt) = tl {
                if let Statement::Let {
                    name, ty: Some(ty), ..
                } = stmt.as_ref()
                {
                    return Some((name.clone(), ty.clone()));
                }
            }
            None
        })
        .collect()
}

/// 2026-12-18 (#281): element shapes for every declared array. The general
/// PTX emitter uses this map for byte loads/stores; routing uses the same
/// casting-graph answer, so no Briev type-name match decides whether a node
/// reaches the byte-aware path.
fn array_element_shapes(
    program: &[TopLevel],
    universe: &TypeUniverse,
    int_bits: u64,
) -> std::collections::HashMap<String, SpirvShape> {
    let mut builder = crate::backend::spirv::SpirvBuilder::new().with_universe(universe, int_bits);
    field_type_map(program)
        .into_iter()
        .filter_map(|(name, ty)| {
            let elem = match &ty {
                Type::Vector(inner, _) => inner.as_ref(),
                Type::Applied(_, args) => args.first()?,
                _ => return None,
            };
            builder.shape_of(elem).ok().map(|shape| (name, shape))
        })
        .collect()
}

fn byte_array_shape(shape: Option<SpirvShape>) -> bool {
    matches!(shape, Some(SpirvShape::Int { bits: 8, .. }))
}

fn node_array_shapes(
    program: &[TopLevel],
    universe: &TypeUniverse,
    int_bits: u64,
    shape: &crate::analysis::accel::KernelShape,
) -> (std::collections::HashMap<String, SpirvShape>, bool) {
    let shapes: std::collections::HashMap<String, SpirvShape> =
        array_element_shapes(program, universe, int_bits)
            .into_iter()
            .filter(|(name, _)| {
                shape.read_buffers.contains(name) || shape.write_buffers.contains(name)
            })
            .collect();
    let has_byte_arrays = shapes.values().any(|shape| byte_array_shape(Some(*shape)));
    (shapes, has_byte_arrays)
}

fn shape_touches_byte_array(
    shape: &crate::analysis::accel::KernelShape,
    array_shapes: &std::collections::HashMap<String, SpirvShape>,
) -> bool {
    shape
        .read_buffers
        .iter()
        .chain(&shape.write_buffers)
        .any(|field| byte_array_shape(array_shapes.get(field).copied()))
}

fn cooperative_allowed(shape: &crate::analysis::accel::KernelShape, has_byte_arrays: bool) -> bool {
    !has_byte_arrays && crate::backend::spirv::kernel::is_cooperative_shape(shape)
}

/// Specialised PTX lanes assume 32-bit float state. When a node touches an
/// 8-bit array, it stays on the general byte-aware loop (flat 64-thread
/// geometry) so no float matcher reinterprets byte storage.
fn float_specialisation_plan(
    shape: &crate::analysis::accel::KernelShape,
    consts: &std::collections::HashMap<String, Expr>,
    has_byte_arrays: bool,
) -> (bool, bool, bool) {
    if has_byte_arrays {
        return (false, false, false);
    }
    let warp_sliced = general::has_warp_slice(&shape.kernel_stmts, consts);
    let deferred = crate::config_tuning::ir_lowering().ptx_deferred_region
        && shape.deferred_normalize.is_some()
        && general::has_deferred_region(&shape.kernel_stmts, &shape.index_var);
    let lane_reduction = general::has_lane_reduction(&shape.kernel_stmts, consts);
    (warp_sliced, deferred, lane_reduction)
}

fn fold_side(e: &Expr, consts: &std::collections::HashMap<String, Expr>) -> Result<i64, String> {
    match e {
        Expr::Decimal(n) => Ok(*n),
        Expr::Identifier(s) => match consts.get(s) {
            Some(Expr::Decimal(n)) => Ok(*n),
            _ => Err(format!("ptx general: count operand '{}' not a constant", s)),
        },
        other => Err(format!(
            "ptx general: count operand {:?} not foldable",
            other
        )),
    }
}

/// Resolve an expression to a literal i64 through the module consts.
fn expr_const_i64(e: &Expr, consts: &std::collections::HashMap<String, Expr>) -> Option<i64> {
    match e {
        Expr::Decimal(v) => Some(*v),
        Expr::Identifier(n) => match consts.get(n) {
            Some(Expr::Decimal(v)) => Some(*v),
            _ => None,
        },
        _ => None,
    }
}

/// 2026-09-30 (Phase 2/3, general reduction-split): the (name, domain) of a
/// deferred node's PTX primary. A split node's PTX image is a *partial*
/// kernel with a different grid contract than the SPIR-V full image — give
/// it a distinct name + CudaOnly domain so compile.rs does not merge it
/// (the full image becomes Vulkan-only). Non-split keeps the plain name as
/// `Shared`.
fn deferred_primary_identity(
    name: &str,
    def_split: u32,
) -> (String, crate::backend::spirv::runner::KernelDomain) {
    use crate::backend::spirv::runner::KernelDomain;
    if def_split > 1 {
        (format!("{name}__partial"), KernelDomain::CudaOnly)
    } else {
        (name.to_string(), KernelDomain::Shared)
    }
}

/// 2026-09-30 (general reduction-split): the split factor for a deferred
/// node plus `(dim, acc_buf, out_buf)` for the combine kernel. `(1, None)`
/// when the split is off, the region does not map, or the emitter
/// preconditions fail.
/// 2026-10-01 (plan §12 item 4): the two split-factor SOURCES —
/// `declared` is the source `split<N>` (also the enablement gate),
/// `plan` is the plan's recorded intent (flag-1 only; `None` on the
/// legacy arm). Bundled to keep `deferred_split_for` under the
/// six-parameter cap (Praetor datalog rule 4).
#[derive(Default)]
struct SplitFactors {
    declared: Option<u32>,
    plan: Option<u64>,
}

/// 2026-10-01 (D14 remainder): the declared `unroll<N>` node modifier
/// (frontend-resolved; the lowering reads it — D2).
fn declared_unroll_override(program: &[TopLevel], name: &str) -> Option<u64> {
    crate::analysis::kernel_plan::declared_modifier(program, name, "unroll")
}

/// 2026-10-01 (D14 remainder, D2): an applied `unroll<N>` override is
/// DISCLOSED — the derived factor is the default; the declaration is the
/// author taking responsibility for the schedule choice.
fn warn_unroll_override(program: &[TopLevel], name: &str, warnings: &mut Vec<String>) {
    let Some(n) = declared_unroll_override(program, name) else {
        return;
    };
    let cfg = crate::config_tuning::ir_lowering().ptx_serial_unroll as u64;
    if n != cfg {
        warnings.push(format!(
            "node '{name}': unroll<{n}> overrides the derived serial-unroll \
             factor {cfg}"
        ));
    }
}

fn deferred_split_for(
    shape: &crate::analysis::accel::KernelShape,
    deferred: bool,
    count: i64,
    consts: &std::collections::HashMap<String, Expr>,
    factors: SplitFactors,
) -> (u32, Option<(i64, String, String)>, Option<String>) {
    // 2026-09-30 (D2): a declared `split<N>` (source) enables the split and
    // pins the factor; otherwise it needs the deferred region + the config
    // knob. Source > config > model. (D28/D29): a declared split that ends
    // up unapplied is returned as a bare why-string — the call site names
    // the node, and `irr` silences site-locally.
    let declared = factors.declared.filter(|n| *n > 1);
    if declared.is_none()
        && !(deferred && crate::config_tuning::ir_lowering().ptx_deferred_split == 1)
    {
        return (1, None, None);
    }
    let Some((kve, dime, acc_buf, out_buf)) =
        general::deferred_region_info(&shape.kernel_stmts, &shape.index_var)
    else {
        let w = declared.map(|n| {
            format!(
                "split<{}> not applied — the node has no deferred reduction region (an accumulator folded over the index var); split applies to that form. Fix: declare the split on the reducing node, or `irr`.",
                n
            )
        });
        return (1, None, w);
    };
    let (Some(kv), Some(dim)) = (expr_const_i64(&kve, consts), expr_const_i64(&dime, consts))
    else {
        let w = declared.map(|n| {
            format!(
                "split<{}> not applied — the reduction bounds are not compile-time constants. Fix: constant bounds, or `irr`.",
                n
            )
        });
        return (1, None, w);
    };
    // 2026-10-01 (plan §12 item 4): the plan's recorded intent wins
    // when present (flag-1 arm: `ReduceTree::Split` lowered here); the
    // legacy arm passes None and computes source > model inline. The
    // gates above (declared/deferred/knob) run first on BOTH arms, so a
    // plan factor can only restate a decision the legacy gates already
    // permit — never enable a split the legacy path would refuse.
    let s = match factors.plan {
        Some(p) => p,
        None => match declared {
            Some(n) => n as u64,
            None => crate::analysis::gpu_strategy::reduction_split_factor(count as u64, kv as u64),
        },
    };
    if crate::analysis::kernel_plan::split_eligible(kv, dim, s) {
        (s as u32, Some((dim, acc_buf, out_buf)), None)
    } else {
        let w = declared.map(|n| {
            format!(
                "split<{}> not applied — the reduction length {} must divide by N and the partial length {}/{} must be a warp multiple (32); dims {}. Fix: an N dividing {} with a warp-multiple partial, or `irr`.",
                n, kv, kv, n, dim, kv
            )
        });
        (1, None, w)
    }
}

/// 2026-10-01 (general reduction-split plan, S4 workspace gate): the S
/// partials materialize in the accumulator buffer as count*S*(2+dim)
/// floats — past the buffer's declared count they clobber the following
/// projection fields (observed: `k` poisoned, so the on-device
/// reference's inputs — not the merge math — were wrong). The plan's
/// gate (`capacity >= count*S*(2+D)`, else S = 1) is enforced here for
/// BOTH the declared modifier and the config knob; only a declared
/// `split<N>` gets the why-string (D28), a knob refusal stays silent
/// like every other knob ineligibility. Undo only alongside an equally
/// sound bound — the OOB must stay impossible.
fn enforce_split_workspace(
    outcome: (u32, Option<(i64, String, String)>, Option<String>),
    count: i64,
    node_split: Option<u32>,
    layout: &crate::backend::spirv::runner::SsboLayout,
) -> (u32, Option<(i64, String, String)>, Option<String>) {
    let (split, info, warn) = outcome;
    let Some((dim, acc_buf, out_buf)) = info else {
        return (split, info, warn);
    };
    let declared = node_split.filter(|n| *n > 1);
    let needed = (count as u64)
        .saturating_mul(split as u64)
        .saturating_mul((2i64.saturating_add(dim)) as u64);
    let Some(acc_cap) = layout
        .fields
        .iter()
        .find(|f| f.name == acc_buf)
        .map(|f| f.count)
    else {
        let w = declared.map(|n| {
            format!(
                "split<{}> not applied — accumulator '{}' has no storage in the kernel layout, so partials cannot be materialized. Fix: keep '{}' a written buffer of at least {} floats, use a smaller N, or `irr`.",
                n, acc_buf, acc_buf, needed
            )
        });
        return (1, None, w);
    };
    if needed > acc_cap {
        let w = declared.map(|n| {
            format!(
                "split<{}> not applied — the workspace needs {} floats ({} work items x {} slices x (2 + {})) but accumulator '{}' has {}. Fix: size '{}' to at least {} floats, use a smaller N, or `irr`.",
                n, needed, count, n, dim, acc_buf, acc_cap, acc_buf, needed
            )
        });
        return (1, None, w);
    }
    (split, Some((dim, acc_buf, out_buf)), warn)
}

/// 2026-09-30 (general reduction-split): the combine-push context.
struct CombinePush<'a> {
    name: &'a str,
    layout: &'a crate::backend::spirv::runner::SsboLayout,
    shape: &'a crate::analysis::accel::KernelShape,
    count: i64,
    info: (i64, String, String),
    split: u32,
}

/// 2026-09-30 (general reduction-split): emit + push the `<node>__combine`
/// companion RunnerKernel (dispatched after the partial by the runner).
fn push_deferred_combine(out: &mut Vec<RunnerKernel>, cp: CombinePush<'_>) -> Result<(), String> {
    let (dim, acc_buf, out_buf) = cp.info;
    let combine = general::emit_deferred_combine_ptx(
        cp.layout,
        &acc_buf,
        &out_buf,
        general::CombineSpec {
            count: cp.count,
            dim,
            split: cp.split as u64,
        },
    )?;
    let cblob = if crate::config_tuning::ir_lowering().ptx_emit_cubin {
        compile_cubin(&combine, 64).unwrap_or_else(|| combine.into_bytes())
    } else {
        combine.into_bytes()
    };
    out.push(RunnerKernel {
        name: format!("{}__combine", cp.name),
        spirv: cblob,
        opencl_spirv: Vec::new(),
        image_plans: Vec::new(),
        index_var: cp.shape.index_var.clone(),
        count_expr: cp.shape.count_expr.clone().unwrap_or(Expr::Decimal(0)),
        work_cols: None,
        cooperative: false,
        tiled: false,
        tensor: false,
        tensor_tile_rows: 1,
        ptx_tensor: false,
        fused_mma: false,
        fused_mma_blocks_div: 0,
        block_threads: dim as u32,
        shared_bytes: 0,
        touched_fields: crate::backend::spirv::runner::kernel_touched_fields(cp.shape),
        ptx: Vec::new(),
        cuda_scalar_reads: None,
        block_per_workitem: true,
        geometry: crate::backend::spirv::runner::DispatchGeometry::Plain,
        owner: cp.name.to_string(),
        domain: crate::backend::spirv::runner::KernelDomain::CudaOnly,
    });
    Ok(())
}

/// 2026-09-30 (gpu-syntax-decision-record D1/D2): a node's declared shape
/// annotation value (`stage`/`tile`), if any. Source declarations override
/// the cost model and the config knobs (precedence: source > config > model).
fn node_shape_annotation<'a>(program: &'a [TopLevel], name: &str, key: &str) -> Option<&'a Expr> {
    fn from_txn<'a>(t: &'a crate::ast::top::Transaction, key: &str) -> Option<&'a Expr> {
        t.modifiers
            .iter()
            .find(|m| m.name == key)
            .and_then(|m| m.value.as_ref())
    }
    for item in program {
        match item {
            TopLevel::Transaction(t) if t.name == name => return from_txn(t, key),
            TopLevel::SyncGroup { item, .. } => {
                if let TopLevel::Transaction(t) = item.as_ref() {
                    if t.name == name {
                        return from_txn(t, key);
                    }
                }
            }
            _ => {}
        }
    }
    None
}

/// The declared `stage<N>` pipeline depth of a node (D1/D2), if any.
fn node_stage_modifier(program: &[TopLevel], name: &str) -> Option<usize> {
    match node_shape_annotation(program, name, "stage") {
        Some(Expr::Decimal(n)) if *n > 0 => Some(*n as usize),
        _ => None,
    }
}

/// The declared `tile<M,N>` CTA tile of a node (D1/D2), in elements.
fn node_tile_modifier(program: &[TopLevel], name: &str) -> Option<(u64, u64)> {
    match node_shape_annotation(program, name, "tile") {
        Some(Expr::Tuple(v)) if v.len() == 2 => match (&v[0], &v[1]) {
            (Expr::Decimal(a), Expr::Decimal(b)) if *a > 0 && *b > 0 => {
                Some((*a as u64, *b as u64))
            }
            _ => None,
        },
        _ => None,
    }
}

/// A declared `tile<M,N>` (elements) → the warp grid `(mw, nw)`, when the
/// element tile divides the warp tile `(16·mh) × (8·gr)`. `None` otherwise
/// (the caller falls back to the cost model).
/// 2026-09-30 (D29): is the site-local `irr` silencer declared on the node?
/// Warnings-only (D29): it never suppresses errors, and never changes what
/// the tier emits — only whether a declared-size warning is reported.
fn node_irr(program: &[TopLevel], name: &str) -> bool {
    fn txn_has(t: &crate::ast::top::Transaction) -> bool {
        t.modifiers.iter().any(|m| m.name == "irr")
    }
    program.iter().any(|item| match item {
        TopLevel::Transaction(t) => t.name == name && txn_has(t),
        TopLevel::SyncGroup { item, .. } => {
            matches!(item.as_ref(), TopLevel::Transaction(t) if t.name == name && txn_has(t))
        }
        _ => false,
    })
}

fn tile_to_mw_nw(tile: Option<(u64, u64)>, warp_mh: usize, gr: usize) -> Option<(usize, usize)> {
    let (tm, tn) = tile?;
    let (row, col) = (16 * warp_mh, 8 * gr);
    if tm as usize % row != 0 || tn as usize % col != 0 {
        return None;
    }
    let (m, n) = (tm as usize / row, tn as usize / col);
    (m > 0 && n > 0).then_some((m, n))
}

/// 2026-09-30 (D28): the declared tile is not an mma-atom multiple — the
/// model tile is used instead. Pure; `irr` is checked by the caller.
fn tile_atom_warning(name: &str, tm: u64, tn: u64, row: usize, col: usize) -> Option<String> {
    (tm as usize % row != 0 || tn as usize % col != 0).then(|| {
        format!(
            "node '{}': tile<{},{}> not applied — tile rows must be a multiple of {} and columns of {} (the mma atom); the model tile is used instead. Fix: declare a multiple (e.g. tile<128,128>) or mark the site `irr`.",
            name, tm, tn, row, col
        )
    })
}

/// 2026-09-30 (D28): the declared tile is an atom multiple but the program
/// shape does not divide into that grid — the single-warp kernel is used.
fn tile_shape_warning(
    name: &str,
    tile: (u64, u64),
    shape: (i64, i64),
    quantum: (usize, usize),
) -> String {
    let (tm, tn) = tile;
    let (m, n) = shape;
    let (row, col) = quantum;
    format!(
        "node '{}': tile<{},{}> not applied — the shape ({}x{}) does not divide into {}-element warp rows / {}-element columns at this grid; the single-warp kernel is used. Fix: a tile matching the shape's divisibility, or `irr`.",
        name, tm, tn, m, n, row, col
    )
}

/// 2026-09-30 (D28): stage<1> disables the software pipeline.
fn stage_pipeline_warning(name: &str, n: u32) -> Option<String> {
    (n < 2).then(|| {
        format!(
            "node '{}': stage<{}> disables the software pipeline (no cross-stage overlap of the global-to-shared loads); the model pipelines them. Fix: stage<2> or more, or drop the modifier.",
            name, n
        )
    })
}

/// 2026-09-30 (D28/D29): the declared-tile warnings — mma-atom alignment
/// plus grid divisibility. `tile` is None when undeclared or when the site
/// declares `irr` (the caller filters); None yields no warnings.
fn tile_size_warnings(
    name: &str,
    tile: Option<(u64, u64)>,
    quantum: (usize, usize),
    plan: (i64, i64),
    mw_ok: bool,
) -> Vec<String> {
    let Some((tm, tn)) = tile else {
        return Vec::new();
    };
    let mut out = Vec::new();
    if let Some(w) = tile_atom_warning(name, tm, tn, quantum.0, quantum.1) {
        out.push(w);
    }
    if !mw_ok {
        out.push(tile_shape_warning(name, (tm, tn), plan, quantum));
    }
    out
}

/// Dispatch geometry + ptxas register cap for a general node.
/// 2026-09-30 (stage-5 5c): the warp-sliced thread count derives from the
/// config warp count — the emitter's block_threads arm uses the same
/// helper, so desc and emission cannot desync. The second
/// `compile_cubin` argument is -maxrregcount (NOT the block size): the
/// 1024-thread deferred region needs ≤ 64 regs per thread to fit an SM's
/// register file (M1-finish).
fn general_node_geometry(deferred: bool, warp_sliced: bool) -> (u32, u32) {
    let block_threads = if deferred {
        1024
    } else if warp_sliced {
        general::warp_slice_block_threads(crate::config_tuning::ir_lowering().ptx_warp_slice_warps)
    } else {
        64
    };
    let maxnreg = if deferred { 64 } else { block_threads };
    (block_threads, maxnreg)
}

/// Cubin-or-text blob: offline ptxas when the config asks for it, the PTX
/// text itself otherwise (the runtime JITs it — historical path).
fn general_blob(ptx: String, maxnreg: u32) -> Vec<u8> {
    if crate::config_tuning::ir_lowering().ptx_emit_cubin {
        compile_cubin(&ptx, maxnreg).unwrap_or_else(|| ptx.into_bytes())
    } else {
        ptx.into_bytes()
    }
}

/// The emission-time parts of a general node's desc (2026-10-01): the
/// runner-kernel literal lives in `general_kernel` so the emission body
/// stays flat.
struct GeneralKernelParts {
    kname: String,
    kdomain: crate::backend::spirv::runner::KernelDomain,
    blob: Vec<u8>,
    block_threads: u32,
    /// 2026-09-18 (P1 lane-coverage fix): lane-mapped reduction kernels
    /// treat each block as one work item — dispatch multiplies count by
    /// block_threads so the CUDA driver launches `count` blocks of 64
    /// threads. 2026-09-19 (M1): warp-sliced serial reductions use the
    /// same dispatch model at block_threads 128 (4 warp slices + shared-
    /// memory merge — plan general-machinery).
    block_per_workitem: bool,
    def_split: u32,
}

/// Assemble the general node's primary RunnerKernel from ctx + parts.
fn general_kernel(ctx: &GeneralNodeCtx<'_>, p: GeneralKernelParts) -> RunnerKernel {
    let shape = ctx.shape;
    RunnerKernel {
        name: p.kname,
        spirv: p.blob,
        opencl_spirv: Vec::new(),
        image_plans: Vec::new(),
        index_var: shape.index_var.clone(),
        count_expr: shape.count_expr.clone().unwrap_or(Expr::Decimal(0)),
        work_cols: None,
        cooperative: false,
        tiled: false,
        tensor: false,
        tensor_tile_rows: 1,
        ptx_tensor: false,
        fused_mma: false,
        fused_mma_blocks_div: 0,
        block_threads: p.block_threads,
        shared_bytes: 0,
        touched_fields: crate::backend::spirv::runner::kernel_touched_fields(shape),
        ptx: Vec::new(),
        cuda_scalar_reads: None,
        block_per_workitem: p.block_per_workitem,
        geometry: if p.def_split > 1 {
            crate::backend::spirv::runner::DispatchGeometry::Split {
                factor: p.def_split,
            }
        } else {
            crate::backend::spirv::runner::DispatchGeometry::Plain
        },
        owner: ctx.name.clone(),
        domain: p.kdomain,
    }
}

/// 2026-09-30 (general reduction-split): the combine companion, from ctx.
fn push_combine(
    out: &mut Vec<RunnerKernel>,
    ctx: &GeneralNodeCtx<'_>,
    count: i64,
    info: (i64, String, String),
    split: u32,
) -> Result<(), String> {
    push_deferred_combine(
        out,
        CombinePush {
            name: &ctx.name,
            layout: ctx.layout,
            shape: ctx.shape,
            count,
            info,
            split,
        },
    )
}

/// 2026-10-01 (KernelPlan Phase 2.4, plan
/// 2026-09-30-kernel-plan-and-per-target-lowering.md §7): the general
/// family's emission, extracted from `build_ptx_kernels`. Two arms, one
/// body: `plan: None` is the legacy inline path (flag 0, byte-identical);
/// `plan: Some(..)` is the strangler adapter arm (flag 1) — the plan gates
/// emission on its identity and proofs before the same emitter runs.
/// Wiring: `backend::gpu_lowering::PtxGeneralLowering::lower`.
pub(crate) fn emit_general_node(
    ctx: &crate::backend::gpu_lowering::GeneralNodeCtx<'_>,
    plan: Option<&crate::analysis::kernel_plan::KernelPlan>,
) -> Result<(Vec<RunnerKernel>, Vec<String>), String> {
    let int_bits = ctx.int_bits;
    let irr_free = ctx.irr_free;
    let GeneralNodeCtx {
        name,
        shape,
        program,
        layout,
        universe,
        ..
    } = ctx;
    crate::backend::gpu_lowering::admission_gates(name, plan)?;
    let mut out = Vec::new();
    let mut size_warnings = Vec::new();
    // 2026-10-03 (declared matmul retirement — plan
    // `2026-10-03-declared-matmul-gemmplan-retirement.md`): a body with
    // the matmul facts but no declaration lowered through the general
    // path — advise the declaration. Detection for ADVICE; the
    // declaration is the specialization channel (Rules 23/24).
    // Cooperative/deferred-claimed nodes never reach this emitter.
    if let Some(g) = crate::analysis::gemm_shape::detect_gemm_shape(shape, program) {
        size_warnings.push(format!(
            "node '{name}': the body has the matmul facts (M={}, N={}, K={}, \
             {} x {} -> {}) but the tensor path follows the declaration - \
             call matmul!({}, {}, {}, M, N, K, {}, <elem type>) from \
             std/numeric.bv to specialize",
            g.m,
            g.n,
            g.k,
            g.a_field,
            g.b_field,
            g.y_field,
            g.a_field,
            g.b_field,
            g.y_field,
            shape.index_var,
        ));
    }
    // 2026-10-03 (M3, plan `2026-10-03-m3-row-form-lowering.md`): the
    // DECLARED row shapes (softmax_rows!/dot!) lower HERE, in the row
    // form — the body synthesized into lane-chunked rounds with
    // `SubgroupFMax#`/`SubgroupFAdd#`, the work binding = row = ctaid.y
    // with the lane = tid.x (block 32; the runner's cooperative geometry
    // = 32x rows, already keyed on is_cooperative_shape). This REPLACES
    // the hand-written cooperative emitters (retired; the verdicts in
    // `benchmarks/results/2026-10-03-emitter-retirement-ab.md`).
    // Scope the shape map to this node's actual buffers. A module can hold
    // a byte array and unrelated float reductions; a global "any byte array"
    // test would demote every float node in the module off its specialised
    // cooperative/deferred path.
    let (array_shapes, has_byte_arrays) = node_array_shapes(program, universe, int_bits, shape);
    let cooperative = cooperative_allowed(shape, has_byte_arrays);
    let shape_owned;
    let shape = if cooperative {
        let consts = module_expr_consts(program);
        let red = shape
            .reduction
            .as_ref()
            .expect("cooperative shape carries its reduction");
        let inner = match &red.inner {
            Expr::Identifier(n) => match consts.get(n) {
                Some(Expr::Decimal(v)) => *v as u64,
                _ => {
                    return Err(format!(
                        "row-form lowering: reduction length '{}' is not a literal const",
                        n
                    ));
                }
            },
            Expr::Decimal(v) => *v as u64,
            other => {
                return Err(format!(
                    "row-form lowering: reduction length {other:?} must be a literal const"
                ));
            }
        };
        use crate::analysis::accel::ReductionKind;
        // The lane = `GetLocalId#(0)`: the PTX row form binds the row =
        // `ctaid.y` (the global id is the ROW there, not the linearized
        // lane), so both syntheses are PTX-local.
        shape_owned = match red.kind {
            ReductionKind::Softmax => general::synthesize_row_softmax(shape, red, inner),
            ReductionKind::Dot => general::synthesize_row_dot(shape, red, inner),
            // 2026-11-06 (§12 W3): the Sum idiom lane is SPIR-V-owned (the
            // flat-1D `row = gid>>5` synthesis needs no PTX row form), and
            // the PTX cooperative router (is_cooperative_shape) never
            // claims Sum — this arm is exhaustiveness only; the shape goes
            // through the general lowering.
            // 2026-11-06 (§12 W3): the Sum idiom lane is SPIR-V-owned (the
            // flat-1D `row = gid>>5` synthesis needs no PTX row form), and
            // the PTX cooperative router (is_cooperative_shape) never
            // claims Sum — this arm is exhaustiveness only; the shape goes
            // through the general lowering unchanged.
            // 2026-11-06 (§12 W3/W3.1): Sum/Product/Min/Max idiom lanes are
            // SPIR-V-owned (the flat-1D synthesis needs no PTX row form),
            // and the PTX cooperative router (is_cooperative_shape) never
            // claims them — these arms are exhaustiveness only; the shapes
            // go through the general lowering unchanged.
            ReductionKind::Sum
            | ReductionKind::Product
            | ReductionKind::Min
            | ReductionKind::Max => (*shape).clone(),
        };
        &shape_owned
    } else {
        shape
    };
    let consts = module_expr_consts(program);
    let count = crate::analysis::kernel_plan::fold_count(shape, &consts)?;
    // 2026-09-19 (M1 warp-sliced reductions, plan general-machinery): a
    // sliced kernel is a 128-thread block-per-workitem dispatch (4 warp
    // slices + shared-memory merge) — the desc carries the geometry so
    // the runtime dispatches `count` blocks of 128.
    // 2026-09-20 (M2 deferred normalizer): the deferred-region dispatch
    // is a FRONTEND decision — `deferred_normalize` proves the
    // deferrable-normalize structure in analysis. The backend's detailed
    // matcher only extracts emission parts; without the frontend proof it
    // never takes this path.
    let (warp_sliced, deferred, lane_reduction) =
        float_specialisation_plan(shape, &consts, has_byte_arrays);
    // 2026-09-30 (general reduction-split, plan
    // 2026-09-30-general-reduction-split.md): split an underfilled
    // deferred region across S CTAs + a combine pass. DEFAULT OFF
    // (`ptx_deferred_split: 0`); see the plan for the dual-lane
    // enablement prerequisite.
    let node_split = crate::analysis::kernel_plan::declared_split_factor(program, name);
    // 2026-10-01 (item 4): flag-1 lowers the plan's split intent;
    // flag 0 passes None (legacy source > model, byte-identical).
    let plan_factor = plan.and_then(|p| p.split_tree_factor());
    let (def_split, def_info, split_warn) = enforce_split_workspace(
        deferred_split_for(
            shape,
            deferred,
            count,
            &consts,
            SplitFactors {
                declared: node_split,
                plan: plan_factor,
            },
        ),
        count,
        node_split,
        &layout,
    );
    // 2026-09-30 (D28/D29): a declared split that ends up unapplied is
    // warned, not silent — `irr` silences site-locally.
    if let Some(why) = split_warn.filter(|_| irr_free) {
        size_warnings.push(format!("node '{}': {}", name, why));
    }
    let ptx = general::emit_general_ptx(
        shape,
        count,
        &layout,
        &consts,
        universe,
        // 2026-10-01 (D14 remainder): the declared `unroll<N>` rides the
        // opts (frontend-resolved); the override disclosure (D2) rides
        // the kernel warnings below.
        general::GeneralEmitOpts {
            int_bits,
            deferred_split: def_split as u64,
            unroll_override: declared_unroll_override(program, name),
            online_override: None, // overrides = test seam only
            deferred_region_override: None,
            row_form: cooperative,
            row_index_var: shape.index_var.clone(),
            array_shapes,
            has_byte_arrays,
        },
    )?;
    warn_unroll_override(program, name, &mut size_warnings);
    // 2026-10-03 (M3): the row-form kernels dispatch 32 LANES per row
    // (the synthesized body is written for the 32-lane chunk) — the
    // general 64-thread geometry would double-cover the indices and read
    // OOB past the row length.
    let (block_threads, maxnreg) = if cooperative {
        (32, 0)
    } else {
        general_node_geometry(deferred, warp_sliced)
    };
    let blob = general_blob(ptx, maxnreg);
    let (kname, kdomain) = deferred_primary_identity(name, def_split);
    out.push(general_kernel(
        ctx,
        GeneralKernelParts {
            kname,
            kdomain,
            blob,
            block_threads,
            block_per_workitem: deferred || warp_sliced || lane_reduction,
            def_split,
        },
    ));
    // 2026-09-30 (general reduction-split): the combine companion.
    if def_split > 1 {
        if let Some(info) = def_info {
            push_combine(&mut out, ctx, count, info, def_split)?;
        }
    }
    Ok((out, size_warnings))
}

/// 2026-10-01 (KernelPlan Phase 2.4, plan
/// 2026-09-30-kernel-plan-and-per-target-lowering.md §7): the tensor
/// family's emission, extracted from `build_ptx_kernels`. Two arms, one
/// body: `kplan: None` is the legacy inline path (flag 0,
/// byte-identical); `Some(..)` is the strangler adapter arm (flag 1) —
/// the plan gates emission on its identity and proofs before the same
/// emitter runs. Wiring: `backend::gpu_lowering::PtxTensorLowering`.
/// The `GemmPlan` (field names, m/n/k) is structural material the plan
/// does not yet carry — derived by the same matcher on both arms.
pub(crate) fn emit_gemm_node(
    ctx: &crate::backend::gpu_lowering::GemmNodeCtx<'_>,
    gemm: crate::backend::spirv::gemm::GemmPlan,
    kplan: Option<&crate::analysis::kernel_plan::KernelPlan>,
) -> Result<(RunnerKernel, Vec<String>), String> {
    let irr_free = ctx.irr_free;
    let GemmNodeCtx {
        name,
        shape,
        program,
        layout,
        universe,
        schedule,
        ..
    } = ctx;
    crate::backend::gpu_lowering::admission_gates(name, kplan)?;
    let plan = gemm;
    let mut size_warnings = Vec::new();
    // 2026-09-14 (Matrix type plan): when the a/b/y fields carry
    // Matrix<T,R,C> types, validate that the type-shape M/N/K matches
    // the body-derived shape. The type is the contract (Rule 1).
    gemm_check_matrix_types(name, &plan, program, universe)?;
    let find_off = |field: &str| -> Result<u64, String> {
        layout
            .fields
            .iter()
            .find(|f| f.name == field)
            .map(|f| f.proj_offset)
            .ok_or_else(|| format!("ptx: node '{}': field '{}' not in layout", name, field))
    };
    let a_off = find_off(&plan.a_field)?;
    let b_off = find_off(&plan.b_field)?;
    let y_off = find_off(&plan.y_field)?;
    // 2026-09-14 (gpu_schedule Phase 4a): epilogue fusion — if this GEMM
    // is the producer of a pure-scale consumer, write the consumer's
    // output field with the scale applied, and drop the consumer node.
    // 2026-09-15: the f16 tensor epilogue (packed f16x2 mul) is verified
    // correct on the f16-acc tier; f32 naive always fuses. The schedule
    // gates f16 fusions on f16_acc, so a fusion here is always
    // applicable.
    let fusion = schedule.fusions.iter().find(|f| f.producer == *name);
    let a_elem = layout
        .fields
        .iter()
        .find(|fl| fl.name == plan.a_field)
        .map(|fl| fl.elem_bytes)
        .unwrap_or(4);
    let (y_off, epilogue_scale) = match fusion {
        Some(f) => (find_off(&f.out_field)?, Some(f.scale)),
        _ => (y_off, None),
    };

    // f16 a/b → the tensor tier (S3b mma kernel); f32 → the naive tier.
    // The tensor tier needs M%32, N%16, K%16 (warp-tile geometry).
    let a_elem = layout
        .fields
        .iter()
        .find(|f| f.name == plan.a_field)
        .map(|f| f.elem_bytes)
        .unwrap_or(4);
    let y_elem = layout
        .fields
        .iter()
        .find(|f| f.name == plan.y_field)
        .map(|f| f.elem_bytes)
        .unwrap_or(4);
    let tensor = a_elem == 2 && plan.m % 32 == 0 && plan.n % 16 == 0 && plan.k % 16 == 0;

    let f16_acc = crate::config_tuning::ir_lowering().ptx_tensor_f16acc;
    let (stages, stages_cfg, stage_warn) = gemm_stage_plan(program, name, f16_acc);
    // 2026-09-30 (D28/D29): a declared stage that defeats the pipeline
    // is warned, not silent — unless the site declares `irr`.
    if let Some(w) = stage_warn.filter(|_| irr_free) {
        size_warnings.push(w);
    }
    let count_expr = shape.count_expr.clone().unwrap_or(Expr::Decimal(0));
    let tin = GemmTierIn {
        name,
        plan: &plan,
        program,
        a_off,
        b_off,
        y_off,
        a_elem,
        y_elem,
        epilogue_scale,
        f16_acc,
        stages,
        stages_cfg,
        irr_free,
    };
    let (ptx, ptx_tensor, block_threads, shared_bytes) =
        gemm_codegen(&tin, tensor, &mut size_warnings)?;
    let blob = gemm_blob(ptx, f16_acc);
    let kernel = gemm_runner_kernel(
        name,
        shape,
        GemmKernelOut {
            blob,
            count_expr,
            ptx_tensor,
            block_threads,
            shared_bytes,
        },
    );
    Ok((kernel, size_warnings))
}

/// 2026-10-01 (Phase 2.4 decomposition, Praetor fn ≤100 / cog ≤15): the
/// Matrix-shape contract check extracted from `emit_gemm_node` — same
/// three checks, same errors, one loop instead of three copies (DRY).
fn gemm_check_matrix_types(
    name: &str,
    plan: &crate::backend::spirv::gemm::GemmPlan,
    program: &[TopLevel],
    universe: &TypeUniverse,
) -> Result<(), String> {
    let ftypes = field_type_map(program);
    let checks: [(&str, (i64, i64), (&str, &str)); 3] = [
        (&plan.a_field, (plan.m, plan.k), ("M", "K")),
        (&plan.b_field, (plan.k, plan.n), ("K", "N")),
        (&plan.y_field, (plan.m, plan.n), ("M", "N")),
    ];
    for (field, expect, labels) in checks {
        let Some(ty) = ftypes.get(field) else {
            continue;
        };
        let Some((rows, cols, _)) = universe.matrix_shape(ty) else {
            continue;
        };
        if expect.0 != rows as i64 || expect.1 != cols as i64 {
            return Err(format!(
                "ptx: node '{}': Matrix shape mismatch on '{}': type is {}×{} but body implies {}={}, {}={}",
                name, field, rows, cols, labels.0, expect.0, labels.1, expect.1
            ));
        }
    }
    Ok(())
}

/// 2026-10-01 (Phase 2.4 decomposition): pipeline-stage selection,
/// extracted from `emit_gemm_node`. Returns
/// (stages, stages_cfg, pipeline-warning); the D28/D29 irr gate stays
/// at the push site in `emit_gemm_node`.
fn gemm_stage_plan(
    program: &[TopLevel],
    name: &str,
    f16_acc: bool,
) -> (usize, u32, Option<String>) {
    // f16-acc halves the accumulator registers (64 f32 -> 32 f16x2),
    // funding 64-reg/256T kernels: 4 CTAs/SM at 16KB smem (E4c, 2026-09-13).
    // f32-acc keeps 4 stages (deep pipeline, 1-2 CTAs by config).
    // 2026-09-14 (parity probe P1): stages=3 at the f16acc (2,4) tile
    // (24KB, still 4 CTAs/SM) measured +1.0-1.8% at every large square
    // shape — the auto default (0). `ptx_tensor_stages` overrides (2|3).
    // 2026-09-30 (stage-5 5b): the 2026-09-16 strategy model began
    // returning its own `stages`, which SILENTLY overrode an explicit
    // `ptx_tensor_stages` — the knob went inert at every shape the
    // cost model maps (e.g. 4096³). That violates the override
    // contract (`config_tuning::set_ir_lowering_from_dir`: "a silently
    // ignored override would compile with the wrong tier and poison
    // every measurement"). An EXPLICIT nonzero config now wins over
    // the model; the auto default (0) still lets the model choose,
    // preserving ship behavior byte-for-byte.
    // 2026-09-30 (D2): precedence source > config > model. A declared
    // `stage<N>` (node modifier) strengthens the effective config value,
    // so `resolve_eff_stages` lets it win over the strategy model
    // exactly as an explicit `ptx_tensor_stages` does.
    let stage_source = node_stage_modifier(program, name).map(|n| n as u32);
    let stages_cfg = stage_source.unwrap_or(crate::config_tuning::ir_lowering().ptx_tensor_stages);
    let stages = match stages_cfg {
        0 => {
            if f16_acc {
                3usize
            } else {
                4usize
            }
        }
        v => v as usize,
    };
    let warn = stage_source.and_then(|n| stage_pipeline_warning(name, n));
    (stages, stages_cfg, warn)
}

/// Borrowed inputs for the tensor-tier helpers (Praetor param cap ≤6).
struct GemmTierIn<'a> {
    name: &'a str,
    plan: &'a crate::backend::spirv::gemm::GemmPlan,
    program: &'a [TopLevel],
    a_off: u64,
    b_off: u64,
    y_off: u64,
    a_elem: u32,
    y_elem: u32,
    epilogue_scale: Option<f64>,
    f16_acc: bool,
    stages: usize,
    stages_cfg: u32,
    irr_free: bool,
}

/// 2026-10-01 (Phase 2.4 decomposition): the tensor tier's grid/stage
/// selection — declared `tile<M,N>` / force knobs (D2) ahead of the cost
/// model (2026-09-16 Stage 1) ahead of the legacy walker — plus the
/// D28/D29 declared-tile warnings. Returns (mw, nw, eff_stages, mw_ok,
/// warnings).
/// 2026-10-01 (D14 remainder): the declared `swizzle<N>` and
/// `fragment<m,n,k>` validated against the lane's DEVICE-VERIFIED
/// recipes — the XOR-8 swizzle (16B units, k&7) and the m16n8k16
/// fragment atom. A restatement of the recipe is legal (None — nothing
/// is overridden); any other shape returns a loud capability note
/// naming the recipe (a new swizzle/fragment pattern is a new
/// fill+ldmatrix+store CONTRACT, not a knob — the kernel-rule device
/// gate applies before any such pattern ships).
fn validate_swizzle_fragment_recipes(program: &[TopLevel], name: &str) -> Option<String> {
    match node_shape_annotation(program, name, "swizzle") {
        Some(Expr::Decimal(n)) if *n == 8 => {}
        Some(other) => {
            return Some(format!(
                "node '{}': swizzle<{:?}> is not implemented on the tensor lane - the \
                 lane lowers the XOR-8 swizzle (16B units, k&7) only; declare \
                 swizzle<8> or drop the modifier",
                name, other
            ));
        }
        None => {}
    }
    match node_shape_annotation(program, name, "fragment") {
        Some(Expr::Tuple(v))
            if v.len() == 3
                && matches!(&v[0], Expr::Decimal(16))
                && matches!(&v[1], Expr::Decimal(8))
                && matches!(&v[2], Expr::Decimal(16)) => {}
        Some(other) => {
            return Some(format!(
                "node '{}': fragment<{:?}> is not implemented on the tensor lane - the \
                 lane lowers the m16n8k16 fragment atom only; declare \
                 fragment<16,8,16> or drop the modifier",
                name, other
            ));
        }
        None => {}
    }
    None
}

fn gemm_select_grid(
    tin: &GemmTierIn<'_>,
    warp_mh: usize,
    gr: usize,
) -> (usize, usize, usize, bool, Vec<String>) {
    // On-device sweep (2026-09-10, 4096^3): the f32 kernel's best is
    // (4,2)@256T (16.6) — 2 CTAs/SM beat the 1-CTA wide tile.
    // 2026-09-13 (E4c): the f16acc cap drops to 256 — the 8-warp CTA
    // with 4 co-resident CTAs/SM (16KB smem, 64 regs) beats the
    // (4,4)@512T x2 point on every large square shape (nw-first walker
    // lands (2,4)@256T; see select_mw_nw for the A/B numbers).
    let thread_cap = 256;
    // 2026-09-30 (5b Phase 3): the shape model may now choose 512-thread
    // wide tiles (e.g. (2,8)=128×256) for DRAM-bound shapes; the legacy
    // `select_mw_nw` fallback keeps its historical 256 cap.
    let strategy_thread_cap = 512;
    // Select mw/nw for multi-warp CTA. The mw kernel needs
    // M%(16*mhr*mw)==0 and N%(8*gr*nw)==0; fall back to single-warp
    // smem kernel when the shape doesn't tile cleanly.
    // 2026-09-16 (shape strategy selector Stage 1): prefer the cost
    // model's strategy (tile + stages chosen from shape evidence,
    // calibrated against cuBLAS); fall back to the legacy walker
    // when the strategy doesn't map (or the model has no candidate).
    let strategy = crate::analysis::gpu_strategy::select(
        tin.plan.m as u64,
        tin.plan.n as u64,
        tin.plan.k as u64,
        &crate::analysis::gpu_strategy::GpuHardware::SM86,
    );
    // 2026-09-30 (D1/D2): a declared `tile<M,N>` (elements) wins over
    // the config force knobs and the strategy model. Non-divisible
    // tiles fall through to the model.
    // 2026-10-01 (D14 remainder): the declared `swizzle<N>` /
    // `fragment<m,n,k>` validate against the lane's device-verified
    // recipes (see `validate_swizzle_fragment_recipes`).
    if let Some(note) = validate_swizzle_fragment_recipes(tin.program, tin.name) {
        return (0, 0, 0, false, vec![note]);
    }
    let node_tile = node_tile_modifier(tin.program, tin.name);
    // 2026-09-30 (D28/D29): a declared tile that is not an mma-atom
    // multiple never silently falls through to the model.
    let (mw, nw, eff_stages) = {
        let fmw = crate::config_tuning::ir_lowering().ptx_tensor_force_mw as usize;
        let fnw = crate::config_tuning::ir_lowering().ptx_tensor_force_nw as usize;
        // A declared `tile<M,N>` or an explicit force pins the grid;
        // both are source/config overrides ahead of the model (D2).
        // A non-divisible declared tile falls through to the model.
        let forced = tile_to_mw_nw(node_tile, warp_mh, gr)
            .or_else(|| (fmw > 0 && fnw > 0).then_some((fmw, fnw)));
        match forced {
            Some((m, n)) => (m, n, tin.stages),
            None => match strategy.and_then(|s| {
                strategy_to_mwnw(&s, warp_mh, tin.plan.m, tin.plan.n, strategy_thread_cap)
            }) {
                Some((mw, nw, st)) => (mw, nw, resolve_eff_stages(tin.stages_cfg, st, tin.stages)),
                None => {
                    let (mw, nw) = select_mw_nw(tin.plan.m, tin.plan.n, thread_cap, warp_mh);
                    (mw, nw, tin.stages)
                }
            },
        }
    };
    let mw_ok =
        tin.plan.m % ((16 * warp_mh * mw) as i64) == 0 && tin.plan.n % ((8 * gr * nw) as i64) == 0;
    // 2026-09-30 (D28/D29): both declared-tile warnings — the atom
    // check and the grid-divisibility fallback — collected here.
    let warnings = tile_size_warnings(
        tin.name,
        node_tile.filter(|_| tin.irr_free),
        (16 * warp_mh, 8 * gr),
        (tin.plan.m, tin.plan.n),
        mw_ok,
    );
    (mw, nw, eff_stages, mw_ok, warnings)
}

/// 2026-10-01 (Phase 2.4 decomposition): the codegen decision — tensor
/// tier (multi-warp mw / single-warp smem) vs the f32 naive tier, with
/// the unsupported-element error verbatim. Returns
/// (ptx, ptx_tensor, block_threads, shared_bytes).
fn gemm_codegen(
    tin: &GemmTierIn<'_>,
    tensor: bool,
    size_warnings: &mut Vec<String>,
) -> Result<(String, bool, u32, u32), String> {
    if !tensor {
        if tin.a_elem != 4 {
            return Err(format!(
                "ptx: node '{}': element size {} bytes — the PTX tier supports \
                 f32 (naive) or f16 with M%32=N%16=K%16=0 (tensor). f16 shapes \
                 that do not tile are not supported yet.\n  why: the tensor \
                 warp-tile geometry fixes M%32, N%16, K%16\n  fix: pad the \
                 shape to multiples of 32/16/16, or use --backend spirv",
                tin.name, tin.a_elem
            ));
        }
        let ptx = naive_gemm_ptx(
            tin.plan.m,
            tin.plan.n,
            tin.plan.k,
            tin.a_elem,
            tin.a_off,
            tin.b_off,
            tin.y_off,
            tin.epilogue_scale,
        );
        return Ok((ptx, false, 64, 0));
    }
    let warp_mh = ptx_warp_mh(tin.f16_acc);
    let gr = 16 / warp_mh;
    let (mw, nw, eff_stages, mw_ok, grid_warnings) = gemm_select_grid(tin, warp_mh, gr);
    size_warnings.extend(grid_warnings);
    if mw_ok && (mw > 1 || nw > 1) {
        // 2026-09-15 (repro): wire the epilogue variant when a
        // fused scale applies (the f16 packed-f16x2 mul path).
        let ptx = match tin.epilogue_scale {
            Some(s) => tensor::tensor_gemm_ptx_smem_mw_epilogue(
                tin.plan.m,
                tin.plan.n,
                tin.plan.k,
                tin.a_off,
                tin.b_off,
                tin.y_off,
                tin.y_elem,
                mw,
                nw,
                tin.f16_acc,
                eff_stages,
                warp_mh,
                s,
            ),
            None => tensor::tensor_gemm_ptx_smem_mw(
                tin.plan.m,
                tin.plan.n,
                tin.plan.k,
                tin.a_off,
                tin.b_off,
                tin.y_off,
                tin.y_elem,
                mw,
                nw,
                tin.f16_acc,
                eff_stages,
                warp_mh,
            ),
        };
        return Ok((
            ptx,
            true,
            (mw * nw * 32) as u32,
            ((mw * warp_mh * 512 + nw * gr * 256) * eff_stages) as u32,
        ));
    }
    // Single-warp smem kernel (32×16 tile, 1 warp).
    let ptx = tensor::tensor_gemm_ptx_smem(
        tin.plan.m, tin.plan.n, tin.plan.k, tin.a_off, tin.b_off, tin.y_off, tin.y_elem,
    );
    Ok((ptx, true, 64, 0))
}

/// 2026-10-01 (Phase 2.4 decomposition): offline ptxas cubin bytes —
/// 2026-09-11 (cubin shipping): prefer cubin; the driver JIT ignores the
/// register cap (166 vs 128 → 1 CTA/SM) and wedges after fault storms.
/// Fallback = PTX text (JIT path).
fn gemm_blob(ptx: String, f16_acc: bool) -> Vec<u8> {
    if crate::config_tuning::ir_lowering().ptx_emit_cubin {
        match compile_cubin(&ptx, if f16_acc { 64 } else { 128 }) {
            Some(bytes) => bytes,
            None => ptx.into_bytes(),
        }
    } else {
        ptx.into_bytes()
    }
}

/// Descriptor assembly for the tensor family (2026-10-01 decomposition).
struct GemmKernelOut {
    blob: Vec<u8>,
    count_expr: Expr,
    ptx_tensor: bool,
    block_threads: u32,
    shared_bytes: u32,
}

/// 2026-10-01 (Phase 2.4 decomposition): the RunnerKernel literal, verbatim.
fn gemm_runner_kernel(
    name: &str,
    shape: &crate::analysis::accel::KernelShape,
    out: GemmKernelOut,
) -> RunnerKernel {
    RunnerKernel {
        name: name.to_string(),
        spirv: out.blob,
        opencl_spirv: Vec::new(),
        image_plans: Vec::new(),
        index_var: shape.index_var.clone(),
        count_expr: out.count_expr,
        work_cols: None,
        cooperative: false,
        tiled: false,
        tensor: false,
        tensor_tile_rows: 1,
        ptx_tensor: out.ptx_tensor,
        fused_mma: false,
        fused_mma_blocks_div: 0,
        block_threads: out.block_threads,
        shared_bytes: out.shared_bytes,
        touched_fields: crate::backend::spirv::runner::kernel_touched_fields(shape),
        ptx: Vec::new(),
        cuda_scalar_reads: None,
        block_per_workitem: false,
        geometry: crate::backend::spirv::runner::DispatchGeometry::Plain,
        owner: name.to_string(),
        domain: crate::backend::spirv::runner::KernelDomain::Shared,
    }
}

pub fn build_ptx_kernels(
    program: &[TopLevel],
    universe: &TypeUniverse,
    int_bits: u64,
    entries: &std::collections::HashMap<String, crate::analysis::accel::AccelEntry>,
    schedule: &crate::analysis::gpu_schedule::GpuSchedule,
) -> Result<(Vec<RunnerKernel>, Vec<String>), String> {
    let mut names: Vec<&String> = entries
        .iter()
        .filter(|(_, e)| e.shape.eligible)
        .map(|(n, _)| n)
        .collect();
    names.sort();
    // 2026-09-30 (D28/D29): declared-size alignment warnings. A declared
    // shape modifier the tier cannot honor is never silent (D28); `irr`
    // (D29) silences site-locally, warnings only.
    let mut size_warnings: Vec<String> = Vec::new();
    // 2026-10-01 (Phase 2.4): the per-node strangler switch — 1 routes
    // both PTX families through `backend::gpu_lowering` (parity-tested),
    // 0 is the legacy inline path (byte-identical, default).
    let plan_lowering = crate::config_tuning::ir_lowering().ptx_plan_lowering == 1;

    // The ONE layout rule — the same `ssbo_layout` the runner uses, so the
    // hardcoded PTX offsets and the runner's field table agree by
    // construction (no image plans in the GEMM tier). 2026-09-15: pass the
    // schedule's reuse map (Phase 3 buffer aliasing) so the PTX kernel
    // offsets match the runner's ALIASED projection — without it the kernel
    // writes s2@131120 while the runner reads s2@98352 (its aliased slot).
    let reuse = crate::backend::spirv::runner::gated_reuse_map(Some(schedule));
    let layout = crate::backend::spirv::runner::ssbo_layout(
        program,
        universe,
        int_bits,
        &std::collections::HashMap::new(),
        reuse.as_ref(),
    )?;
    let array_shapes = array_element_shapes(program, universe, int_bits);
    let mut out = Vec::new();
    // 2026-10-01 (5d, Rule 24 retirement): the fused-attention family is
    // DELETED — the composite + fused online lowering reached decode
    // parity (72.5 µs ≤ the 125 µs target; see 5a results). The chain
    // fusion here emitted it when `ptx_fused_attention` was on; the gate
    // defaulted OFF since 0229d9e2 (10× regression vs the composition),
    // so the family was unreachable dead code. The SPIR-V lane's chain
    // fusion (spirv/runner.rs try_emit_chain_fusion) is separate and
    // alive.
    for name in names {
        // 2026-09-30 (D29): the site-local `irr` silencer, resolved once
        // per node — the D28 size checks consult it.
        let irr_free = !node_irr(program, name);
        let e = &entries[name];
        if shape_touches_byte_array(&e.shape, &array_shapes) {
            // 8-bit arrays mix naturally with Float32 accumulators. Send the
            // node straight to the general emitter: the GEMM/cooperative
            // float-lane matchers assume 32-bit floating state and must not
            // reinterpret byte storage as float. The general emitter is also
            // the only PTX lane that knows how to widen a byte load into its
            // f32 accumulator.
            let ctx = GeneralNodeCtx {
                name: name.clone(),
                shape: &e.shape,
                program,
                layout: &layout,
                universe,
                int_bits,
                irr_free,
            };
            let (ks, ws) = emit_general_node(&ctx, None)?;
            out.extend(ks);
            size_warnings.extend(ws);
            continue;
        }
        if let Some(field) = non_float_array(&e.shape, &layout) {
            // Any other non-float array keeps the typed integer lane. A node
            // mixing an unsupported integer shape with Float will fail that
            // lane honestly rather than being reinterpreted as float.
            let ctx = GeneralNodeCtx {
                name: name.clone(),
                shape: &e.shape,
                program,
                layout: &layout,
                universe,
                int_bits,
                irr_free,
            };
            let kernel = integer::lower(&ctx, schedule).map_err(|why| {
                format!(
                    "node '{name}' accesses array '{}': {why}. Use the Vulkan backend (--backend spirv) for this program",
                    field.name
                )
            })?;
            out.push(kernel);
            continue;
        }
        // 2026-09-14 (gpu_schedule Phase 4a): a fused consumer's work is done
        // by its producer's epilogue — no kernel is emitted for it. The
        // schedule already gates f16 fusions on the f16-acc tier; f32 always
        // fuses. (2026-09-15: the f16 packed-acc epilogue is verified
        // correct; the f32-acc f16 producer has no packed-acc epilogue and
        // would silently drop the scale, so the schedule excludes it.)
        if fused_consumer_applies(schedule, &layout, name) {
            continue;
        }
        // 2026-09-17 (M2a increment 3): a recognized cooperative reduction
        // (row softmax, row dot) routes to its dedicated cooperative PTX
        // kernel BEFORE GemmPlan matching — a gemv body is also an N=1 GEMM
        // shape, and letting the GEMM tier claim it produced a tiled kernel
        // under cooperative dispatch (rows 32+ never computed on CUDA).
        // Precedence mirrors the SPIR-V router (is_cooperative_shape).
        // Only TRULY cooperative shapes take the dedicated emitters — the
        // same gate the SPIR-V router uses. A Dot shape whose counter is
        // decomposed (qk/pv: h = t/NKV) is a row-per-thread kernel under
        // 1D dispatch; its reduction field is structural noise and the
        // general emitter handles it. Without this gate the cooperative
        // emitter's hard gates killed the whole PTX build.
        let plan = GemmPlan::match_stmts(&e.shape, program);
        if plan.is_none() {
            // 2026-10-01 (KernelPlan Phase 2.4, plan
            // 2026-09-30-kernel-plan-and-per-target-lowering.md §7): the
            // general family lowers through `backend::gpu_lowering` when
            // `ptx_plan_lowering: 1` — plan as decision record, proofs as
            // gate, the same emitter underneath (strangler; the parity
            // test pins both arms node-for-node, blob-for-blob). Flag 0
            // keeps the legacy inline arm, byte-identical.
            let ctx = crate::backend::gpu_lowering::GeneralNodeCtx {
                name: name.clone(),
                shape: &e.shape,
                program,
                layout: &layout,
                universe,
                int_bits,
                irr_free,
            };
            let (ks, ws) = if plan_lowering {
                let consts = module_expr_consts(program);
                let kplan = crate::analysis::kernel_plan::KernelPlan::from_shape(
                    name,
                    &e.shape,
                    program,
                    &consts,
                    &crate::analysis::gpu_strategy::GpuHardware::SM86,
                );
                let node = crate::backend::gpu_lowering::PtxGeneralLowering { ctx }.lower(
                    &kplan,
                    &crate::analysis::kernel_plan::TargetProfile::ptx_sm86(),
                )?;
                (node.kernels, node.warnings)
            } else {
                emit_general_node(&ctx, None)?
            };
            out.extend(ks);
            size_warnings.extend(ws);
            continue;
        }
        // 2026-10-01 (Phase 2.4, plan §7): the tensor family lowers
        // through `backend::gpu_lowering` when `ptx_plan_lowering: 1`
        // (plan as decision record, identity/proofs as gates); flag 0
        // keeps the legacy inline arm, byte-identical.
        let gemm_plan = plan.unwrap();
        let gctx = crate::backend::gpu_lowering::GemmNodeCtx {
            name: name.clone(),
            shape: &e.shape,
            program,
            layout: &layout,
            universe,
            schedule,
            irr_free,
        };
        let (kernel, ws) = if plan_lowering {
            let kp = crate::analysis::kernel_plan::KernelPlan::from_shape(
                name,
                &e.shape,
                program,
                &module_expr_consts(program),
                &crate::analysis::gpu_strategy::GpuHardware::SM86,
            );
            let node = crate::backend::gpu_lowering::PtxTensorLowering { ctx: gctx }.lower(
                &kp,
                &crate::analysis::kernel_plan::TargetProfile::ptx_sm86(),
            )?;
            let k =
                node.kernels.into_iter().next().ok_or_else(|| {
                    format!("node '{}': the tensor lowering emitted no kernel", name)
                })?;
            (k, node.warnings)
        } else {
            emit_gemm_node(&gctx, gemm_plan, None)?
        };
        out.push(kernel);
        size_warnings.extend(ws);
    }
    Ok((out, size_warnings))
}

fn fused_consumer_applies(
    schedule: &crate::analysis::gpu_schedule::GpuSchedule,
    layout: &crate::backend::spirv::runner::SsboLayout,
    name: &str,
) -> bool {
    let Some(fusion) = schedule
        .fusions
        .iter()
        .find(|fusion| fusion.consumer == name)
    else {
        return false;
    };
    let bytes = layout
        .fields
        .iter()
        .find(|field| field.name == fusion.in_field)
        .map_or(4, |field| u64::from(field.elem_bytes));
    crate::analysis::gpu_schedule::fusion_applies(
        bytes,
        crate::config_tuning::ir_lowering().ptx_tensor_f16acc,
    )
}

/// 2026-11-30: only binary16/binary32 projections can enter the legacy
/// floating emitters. Other representations need a qualified typed image.
fn non_float_array<'a>(
    shape: &crate::analysis::accel::KernelShape,
    layout: &'a crate::backend::spirv::runner::SsboLayout,
) -> Option<&'a crate::backend::spirv::runner::RunnerField> {
    layout.fields.iter().find(|field| {
        field.is_array
            && !(field.type_is_float && matches!(field.elem_bytes, 2 | 4))
            && (shape.read_buffers.contains(&field.name)
                || shape.write_buffers.contains(&field.name))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2026-10-01 (D14 remainder): the declared `swizzle<N>` and
    /// `fragment<m,n,k>` validate against the lane's device-verified
    /// recipes — a restatement is legal, any other shape warns (the
    /// tensor-plan falls through to the model with the recipe note).
    #[test]
    fn declared_swizzle_and_fragment_validate_against_recipes() {
        // Restatements parse and pass validation.
        let src = "swizzle<8> fragment<16,8,16> node gemm [i < 1][i == 1] { i = i + 1; term; };";
        let tokens = crate::lexer::tokenize(src).expect("tokenize");
        let mut p = crate::parser::Parser::new(tokens, src);
        let program = p.parse_program().expect("parse");
        assert_eq!(
            node_shape_annotation(&program, "gemm", "swizzle"),
            Some(&Expr::Decimal(8))
        );
        match node_shape_annotation(&program, "gemm", "fragment") {
            Some(Expr::Tuple(v)) => {
                assert!(matches!(
                    &v[..],
                    [Expr::Decimal(16), Expr::Decimal(8), Expr::Decimal(16)]
                ));
            }
            other => panic!("fragment payload: {other:?}"),
        }
        // validate_swizzle_fragment_recipes: a restatement returns None,
        // a foreign shape carries the recipe note.
        assert_eq!(validate_swizzle_fragment_recipes(&program, "gemm"), None);
        let src_bad = "swizzle<4> node gemm [i < 1][i == 1] { i = i + 1; term; };";
        let tokens_bad = crate::lexer::tokenize(src_bad).expect("tokenize");
        let mut pb = crate::parser::Parser::new(tokens_bad, src_bad);
        let program_bad = pb.parse_program().expect("parse");
        let note = validate_swizzle_fragment_recipes(&program_bad, "gemm")
            .expect("a foreign swizzle notes");
        assert!(
            note.contains("XOR-8") && note.contains("swizzle<8>"),
            "{note}"
        );
        let src_frag = "fragment<32,8,16> node gemm [i < 1][i == 1] { i = i + 1; term; };";
        let tokens_frag = crate::lexer::tokenize(src_frag).expect("tokenize");
        let mut pf = crate::parser::Parser::new(tokens_frag, src_frag);
        let program_frag = pf.parse_program().expect("parse");
        let fnote = validate_swizzle_fragment_recipes(&program_frag, "gemm")
            .expect("a foreign fragment notes");
        assert!(fnote.contains("m16n8k16"), "{fnote}");
    }

    fn node_stage_modifier_reads_declared_stage() {
        // 2026-09-30 (D1/D2): `stage<N>` on a node is read as the effective
        // pipeline depth (source > config > model).
        let src = "stage<2> node gemm [i < 1][i == 1] { i = i + 1; term; };";
        let tokens = crate::lexer::tokenize(src).expect("tokenize");
        let mut p = crate::parser::Parser::new(tokens, src);
        let program = p.parse_program().expect("parse");
        assert_eq!(node_stage_modifier(&program, "gemm"), Some(2));
        assert_eq!(node_stage_modifier(&program, "absent"), None);

        let src2 = "tile<128,128> node gemm [i < 1][i == 1] { i = i + 1; term; };";
        let tokens2 = crate::lexer::tokenize(src2).expect("tokenize");
        let mut p2 = crate::parser::Parser::new(tokens2, src2);
        let program2 = p2.parse_program().expect("parse");
        assert_eq!(node_tile_modifier(&program2, "gemm"), Some((128, 128)));

        let src3 = "split<8> node redu [i < 1][i == 1] { i = i + 1; term; };";
        let tokens3 = crate::lexer::tokenize(src3).expect("tokenize");
        let mut p3 = crate::parser::Parser::new(tokens3, src3);
        let program3 = p3.parse_program().expect("parse");
        // 2026-10-01 (item 4): the modifier parse moved to the plan
        // (source of truth for both lanes) — same declaration, same value.
        assert_eq!(
            crate::analysis::kernel_plan::declared_split_factor(&program3, "redu"),
            Some(8)
        );
    }

    #[test]
    fn node_irr_read_and_silence_helpers_pure() {
        // 2026-09-30 (D29): `irr` is read per node; the D28 helpers warn
        // only on legal-but-misaligned declarations.
        let src = "irr tile<100,100> node g [i < 1][i == 1] { i = i + 1; term; };";
        let tokens = crate::lexer::tokenize(src).expect("tokenize");
        let mut p = crate::parser::Parser::new(tokens, src);
        let program = p.parse_program().expect("parse");
        assert!(node_irr(&program, "g"));
        assert!(!node_irr(&program, "other"));

        // f32 quanta: rows 16, cols 16. tile<100,100> misses both.
        let w = tile_atom_warning("g", 100, 100, 16, 16).expect("misaligned tile warns");
        assert!(
            w.contains("tile<100,100>") && w.contains("multiple of 16"),
            "{w}"
        );
        // Aligned tiles are silent.
        assert!(tile_atom_warning("g", 128, 128, 16, 16).is_none());

        // Shape fallback warning names the actual shape.
        let w2 = tile_shape_warning("g", (128, 128), (192, 256), (16, 16));
        assert!(
            w2.contains("(192x256)") && w2.contains("single-warp"),
            "{w2}"
        );

        // stage<1> defeats the pipeline; stage<2> does not.
        let w3 = stage_pipeline_warning("g", 1).expect("stage<1> warns");
        assert!(w3.contains("stage<1>") && w3.contains("pipeline"), "{w3}");
        assert!(stage_pipeline_warning("g", 2).is_none());
    }

    #[test]
    fn select_mw_nw_respects_warp_aspect() {
        // The divisibility guards follow the warp shape: mhr=4 grows on
        // M%(64*mw)/N%(32*nw), mhr=2 on M%(32*mw)/N%(64*nw).
        assert_eq!(select_mw_nw(4096, 4096, 512, 4), (4, 4), "f16acc 4096^3");
        assert_eq!(select_mw_nw(4096, 4096, 512, 2), (4, 4), "mhr=2 4096^3");
        assert_eq!(select_mw_nw(4096, 4096, 256, 2), (4, 2), "f32 256-cap");
        // E4c (2026-09-13): mhr>=4 walks nw-first — (2,4)@256T beats both
        // (4,4)@512T (+2.3% at 4096^3) and (4,2)@256T (+14%) on-device.
        assert_eq!(
            select_mw_nw(4096, 4096, 256, 4),
            (2, 4),
            "f16acc E4c 4096^3"
        );
        assert_eq!(
            select_mw_nw(2048, 2048, 256, 4),
            (2, 4),
            "f16acc E4c 2048^3"
        );
        assert_eq!(
            select_mw_nw(8192, 8192, 256, 4),
            (2, 4),
            "f16acc E4c 8192^3"
        );
        // 96 rows cannot tile a 64-row warp block (mhr=4): every growth
        // candidate fails the M%(16*mhr*mw) guard, so the selector returns
        // (1,1) and the dispatch falls back to the single-warp kernel.
        // mhr=2 tiles 96 rows (96%32==0), so nw grows to its cap.
        assert_eq!(select_mw_nw(96, 4096, 512, 4), (1, 1));
        assert_eq!(select_mw_nw(96, 4096, 512, 2), (1, 8));
    }

    #[test]
    fn explicit_stage_override_beats_strategy_choice() {
        // 2026-09-30 (stage-5 5b): an explicit ptx_tensor_stages must win
        // over the shape-strategy model's own choice (the knob went inert
        // at 4096³ before this). Auto (0) defers to the model.
        assert_eq!(resolve_eff_stages(0, 3, 3), 3, "auto defers to strategy");
        assert_eq!(resolve_eff_stages(0, 2, 3), 2, "auto defers to strategy=2");
        assert_eq!(
            resolve_eff_stages(2, 3, 2),
            2,
            "explicit 2 wins over model 3"
        );
        assert_eq!(
            resolve_eff_stages(3, 2, 3),
            3,
            "explicit 3 wins over model 2"
        );
    }

    #[test]
    fn naive_gemm_ptx_has_flat_grid_and_guards() {
        let ptx = naive_gemm_ptx(64, 64, 16, 4, 0, 65536, 131072, None);
        assert!(ptx.contains(".entry main"), "entry: {ptx}");
        assert!(
            ptx.contains("setp.ge.u32 %p1, %r3, 4096;"),
            "items guard: {ptx}"
        );
        assert!(ptx.contains("div.u32 %r4, %r3, 64;"), "m = i/N: {ptx}");
        assert!(ptx.contains("rem.u32 %r5, %r3, 64;"), "n = i%N: {ptx}");
        assert!(ptx.contains("add.u64 %rd2, %rd1, 0;"), "a base: {ptx}");
        assert!(ptx.contains("add.u64 %rd3, %rd1, 65536;"), "b base: {ptx}");
        assert!(ptx.contains("add.u64 %rd4, %rd1, 131072;"), "y base: {ptx}");
        assert!(ptx.contains("ld.global.f32"), "f32 loads: {ptx}");
        assert!(ptx.contains("st.global.f32"), "f32 store: {ptx}");
    }

    /// 2026-10-01 (split device-validation): the whole PTX lane for a
    /// `split<8>` deferred node, from source text to emitted kernels.
    /// The two tests below pin both sides of the S4 workspace gate; the
    /// on-device gate (softmax_gate.sh, both lanes) remains the semantic
    /// authority. Split: `sfused_pipeline` (parse → schedule) feeds both
    /// `build_ptx_kernels` and the plan-gate tests that need the ctx
    /// pieces outside the builder.
    fn sfused_pipeline(
        acc_size: &str,
    ) -> (
        Vec<crate::ast::TopLevel>,
        TypeUniverse,
        std::collections::HashMap<String, crate::analysis::accel::AccelEntry>,
        crate::analysis::gpu_schedule::GpuSchedule,
    ) {
        sfused_pipeline_decl(acc_size, "split<8> ")
    }

    /// 2026-10-01 (item 4): `split_mod` selects the node's split
    /// modifier — `""` exercises the model path (source > model has no
    /// source), `"split<7> "` an ineligible declaration (refusal parity).
    fn sfused_pipeline_decl(
        acc_size: &str,
        split_mod: &str,
    ) -> (
        Vec<crate::ast::TopLevel>,
        TypeUniverse,
        std::collections::HashMap<String, crate::analysis::accel::AccelEntry>,
        crate::analysis::gpu_schedule::GpuSchedule,
    ) {
        use crate::ast::PropertyValue;
        let user = format!(
            "const D: Int = 128;
const H: Int = 8;
const NKV: Int = 256;

let h: Int = 0;
let q: Float[1024];
let k: Float[262144];
let v: Float[262144];
let acc: Float[{acc_size}];
let a_out: Float[1024];

{split_mod}async node sfused [h < H][h == H] {{
    softmax_fused!(
        q[h * D + d] * k[h * (D * NKV) + j * D + d],
        v[h * (D * NKV) + j * D + d],
        NKV, D,
        acc, a_out,
        h * D, h * D
    );
    h = h + 1;
    term;
}};"
        );
        let lib = std::fs::read_to_string("lib/std/numeric.bv").expect("read numeric.bv");
        let parse = |src: &str| {
            let tokens = crate::lexer::tokenize(src).expect("lex");
            crate::parser::Parser::new(tokens, src)
                .parse_program()
                .expect("parse")
        };
        let mut items = parse(&user);
        items.extend(parse(&lib));
        let mut pm = crate::plugin::PluginManager::new();
        crate::plugin::loader::extract_inline_stage_blocks(&mut items, &mut pm);
        let expanded = crate::plugin::composite::expand_composites(&mut items, &pm)
            .expect("composite expansion");
        assert_eq!(expanded, 1, "softmax_fused! expands once");
        let mut universe = TypeUniverse::new();
        crate::backend::spirv::normalizer::normalize(&mut items, &mut universe, 64)
            .expect("normalize");
        // 2026-11-08 (attr plan): policy is the compiler mode, not metadata.
        let accel = crate::analysis::accel::analyze(
            &items,
            Some(&universe),
            Some(crate::analysis::accel::AccelMode::TryAll),
        );
        assert!(
            accel
                .get("sfused")
                .map(|e| e.shape.eligible)
                .unwrap_or(false),
            "sfused is an eligible kernel"
        );
        let schedule = crate::analysis::gpu_schedule::build_schedule(
            &items,
            &accel,
            &Default::default(),
            false,
        );
        (items, universe, accel, schedule)
    }

    fn build_sfused(acc_size: &str) -> (Vec<RunnerKernel>, Vec<String>) {
        build_sfused_decl(acc_size, "split<8> ")
    }

    fn build_sfused_decl(acc_size: &str, split_mod: &str) -> (Vec<RunnerKernel>, Vec<String>) {
        let (items, universe, accel, schedule) = sfused_pipeline_decl(acc_size, split_mod);
        build_ptx_kernels(&items, &universe, 64, &accel, &schedule).expect("ptx lane")
    }

    /// 2026-10-01 (S4 workspace gate): partials need count*S*(2+D) =
    /// 8*8*130 = 8320 floats — Float[1024] must refuse with the numbers.
    /// The OOB that poisoned `k` (and with it the on-device reference)
    /// must stay impossible.
    #[test]
    fn naive_gemm_ptx_small_shape() {
        let ptx = naive_gemm_ptx(8, 16, 4, 4, 0, 1024, 2048, None);
        assert!(
            ptx.contains("setp.ge.u32 %p1, %r3, 128;"),
            "8*16 items: {ptx}"
        );
        assert!(ptx.contains("div.u32 %r4, %r3, 16;"), "N: {ptx}");
        assert!(ptx.contains("setp.ge.u32 %p2, %r6, 4;"), "K: {ptx}");
    }

    #[test]
    fn split_deferred_refuses_undersized_workspace() {
        let (kernels, warns) = build_sfused("1024");
        assert!(
            !kernels.iter().any(|k| k.name.ends_with("__partial")),
            "undersized workspace must not split: {:?}",
            kernels.iter().map(|k| &k.name).collect::<Vec<_>>()
        );
        let refusal = warns
            .iter()
            .find(|w| w.contains("not applied"))
            .unwrap_or_else(|| panic!("refusal warned: {warns:?}"));
        assert!(
            refusal.contains("workspace needs 8320 floats") && refusal.contains("'acc' has 1024"),
            "refusal names the shortfall: {refusal}"
        );
        // 2026-10-01 (item 4): the plan arm refuses identically — the
        // workspace gate is a lowering materialization fact on BOTH
        // arms, never invented by the plan.
        let _f = crate::config_tuning::SettingsGuard::install_with(|s| s.ptx_plan_lowering = 1);
        let (kernels2, warns2) = build_sfused("1024");
        assert!(
            !kernels2.iter().any(|k| k.name.ends_with("__partial")),
            "plan arm refuses too: {:?}",
            kernels2.iter().map(|k| &k.name).collect::<Vec<_>>()
        );
        assert_eq!(warns, warns2, "flag 0 / flag 1 refusal warnings identical");
    }

    /// 2026-10-01 (split device-validation): Float[16384] >= 8320 — the
    /// split<8> engages: partial + combine emitted, no "not applied"
    /// refusal, and BOTH blobs statically well-formed (undeclared
    /// registers / malformed immediates are exactly what the CUDA JIT
    /// rejects; shape-string tests could see neither).
    #[test]
    fn split_deferred_emits_well_formed_partial_and_combine_ptx() {
        let (kernels, warns) = build_sfused("16384");
        let names: Vec<&str> = kernels.iter().map(|k| k.name.as_str()).collect();
        assert!(names.contains(&"sfused__partial"), "partial: {names:?}");
        assert!(names.contains(&"sfused__combine"), "combine: {names:?}");
        assert!(
            !warns.iter().any(|w| w.contains("not applied")),
            "split<8> applied cleanly: {warns:?}"
        );
        // Blob forms: ELF (ptxas accepted the PTX during compile_cubin —
        // ITS success is the static validation) or PTX text (cubin emit
        // off/unavailable — then assert_ptx_well_formed applies). Either
        // way a JIT-rejecting blob cannot pass: pre-fix it was rejected
        // text, post-fix it only reaches ELF through ptxas.
        let mut checked = 0;
        for k in &kernels {
            if k.spirv.is_empty() {
                continue;
            }
            checked += 1;
            if k.spirv.starts_with(b"\x7fELF") {
                continue;
            }
            let ptx = std::str::from_utf8(&k.spirv)
                .unwrap_or_else(|_| panic!("kernel '{}' blob is PTX text or ELF", k.name));
            assert!(
                ptx.starts_with(".version"),
                "kernel '{}' unrecognized blob: {:?}",
                k.name,
                &ptx[..ptx.len().min(40)]
            );
            general::assert_ptx_well_formed(ptx);
            if k.name == "sfused__partial" {
                assert!(ptx.contains("rem.u32"), "split decodes ctaid mod S: {ptx}");
            }
        }
        assert!(checked >= 2, "partial + combine blobs checked: {checked}");
        let partial = &kernels
            .iter()
            .find(|k| k.name == "sfused__partial")
            .unwrap();
        assert_eq!(
            partial.geometry,
            crate::backend::spirv::runner::DispatchGeometry::Split { factor: 8 },
            "split geometry on the partial"
        );
        assert_eq!(
            partial.domain,
            crate::backend::spirv::runner::KernelDomain::CudaOnly,
            "partial is the CUDA-lane projection"
        );
    }

    /// 2026-10-01: the strangler parity contract — legacy arm and plan
    /// arm produce the same node set, blobs, and dispatch geometry.
    fn assert_parity(
        legacy: (Vec<RunnerKernel>, Vec<String>),
        planned: (Vec<RunnerKernel>, Vec<String>),
    ) {
        assert_eq!(
            legacy.0.len(),
            planned.0.len(),
            "node count: legacy {:?} planned {:?}",
            legacy.0.iter().map(|k| &k.name).collect::<Vec<_>>(),
            planned.0.iter().map(|k| &k.name).collect::<Vec<_>>()
        );
        for (a, b) in legacy.0.iter().zip(planned.0.iter()) {
            assert_eq!(a.name, b.name, "node name");
            assert_eq!(a.owner, b.owner, "owner of {}", a.name);
            assert_eq!(a.spirv, b.spirv, "blob of {} (byte-for-byte)", a.name);
            assert_eq!(a.geometry, b.geometry, "geometry of {}", a.name);
            assert_eq!(a.block_threads, b.block_threads, "threads of {}", a.name);
            assert_eq!(
                a.block_per_workitem, b.block_per_workitem,
                "dispatch model of {}",
                a.name
            );
            assert_eq!(a.domain, b.domain, "lane domain of {}", a.name);
        }
        assert_eq!(legacy.1, planned.1, "size warnings");
    }

    /// 2026-10-01 (Phase 2.4 strangler, plan
    /// 2026-09-30-kernel-plan-and-per-target-lowering.md §7/§8):
    /// `ptx_plan_lowering: 1` routes the general family through
    /// `backend::gpu_lowering` (plan as decision record, proofs as gate,
    /// the same emitter underneath) — the output must match the legacy
    /// arm node-for-node, blob-for-blob. This parity is what licenses the
    /// eventual default flip.
    #[test]
    fn plan_lowering_parity_with_legacy() {
        let legacy = build_sfused("16384");
        let _g = crate::config_tuning::SettingsGuard::install_with(|s| s.ptx_plan_lowering = 1);
        let planned = build_sfused("16384");
        assert_parity(legacy, planned);
    }

    /// 2026-10-01 (plan §12 item 4): MODEL path parity — no declared
    /// modifier, both knobs on: the plan records the cost-model intent
    /// (`reduction_split_factor_for`) and the legacy arm computes it
    /// inline; flag 1 must emit the identical split. The plan never
    /// reads the knobs (they down-select at lowering only).
    #[test]
    fn plan_lowering_parity_model_split_knob() {
        let _k = crate::config_tuning::SettingsGuard::install_with(|s| {
            s.ptx_deferred_region = true;
            s.ptx_deferred_split = 1;
        });
        let legacy = build_sfused_decl("16384", "");
        assert!(
            legacy.0.iter().any(|k| k.name.ends_with("__partial")),
            "model path engages the split: {:?}",
            legacy.0.iter().map(|k| &k.name).collect::<Vec<_>>()
        );
        let _f = crate::config_tuning::SettingsGuard::install_with(|s| s.ptx_plan_lowering = 1);
        let planned = build_sfused_decl("16384", "");
        assert_parity(legacy, planned);
    }

    /// 2026-10-01 (plan §12 item 4): REFUSAL parity — a declared
    /// `split<7>` is ineligible (256 % 7 != 0): both arms emit no
    /// partial and carry the SAME warning, whether the decision comes
    /// from the plan's intent (degraded to Linear) or inline.
    #[test]
    fn plan_lowering_parity_declared_split_refusal() {
        let legacy = build_sfused_decl("16384", "split<7> ");
        assert!(
            !legacy.0.iter().any(|k| k.name.ends_with("__partial")),
            "ineligible declaration must not split: {:?}",
            legacy.0.iter().map(|k| &k.name).collect::<Vec<_>>()
        );
        let _f = crate::config_tuning::SettingsGuard::install_with(|s| s.ptx_plan_lowering = 1);
        let planned = build_sfused_decl("16384", "split<7> ");
        assert_parity(legacy, planned);
    }

    /// 2026-10-01 (plan §12 item 4): the split facts the PLAN consumes
    /// (`DeferredNormalization::reduce_end`/`normalize_end`, buffers)
    /// must equal the facts the EMITTER matcher resolves
    /// (`deferred_region_info` → la_end/lc_end). If these ever diverge,
    /// the plan's intent would describe a different region than the
    /// one lowered — this pins the equivalence on a real fused fixture.
    #[test]
    fn deferred_facts_agree_between_plan_and_matcher() {
        let (items, _universe, accel, _schedule) = sfused_pipeline("16384");
        let shape = &accel["sfused"].shape;
        let dn = shape
            .deferred_normalize
            .as_ref()
            .expect("deferred proof present");
        let info = general::deferred_region_info(&shape.kernel_stmts, &shape.index_var)
            .expect("matcher region present");
        let consts = module_expr_consts(&items);
        assert_eq!(
            expr_const_i64(&dn.reduce_end, &consts),
            expr_const_i64(&info.0, &consts),
            "kv fact (reduce_end vs la_end)"
        );
        assert_eq!(
            expr_const_i64(&dn.normalize_end, &consts),
            expr_const_i64(&info.1, &consts),
            "dim fact (normalize_end vs lc_end)"
        );
        assert_eq!(dn.acc_buf, info.2, "accumulator buffer");
        assert_eq!(dn.out_buf, info.3, "output buffer");
    }

    /// 2026-10-01 (Phase 2.4): the same parity contract for the TENSOR
    /// family — `PtxTensorLowering` over the `GemmPlan` branch (naive f32
    /// tier here; the f16 mma tier shares the extracted emitter).
    #[test]
    fn plan_lowering_parity_with_legacy_gemm() {
        let (items, universe, accel, schedule) = gemm_pipeline();
        let legacy =
            build_ptx_kernels(&items, &universe, 64, &accel, &schedule).expect("legacy gemm lane");
        assert!(
            legacy.0.iter().any(|k| k.name == "g"),
            "gemm fixture emits its node: {:?}",
            legacy.0.iter().map(|k| &k.name).collect::<Vec<_>>()
        );
        let _g = crate::config_tuning::SettingsGuard::install_with(|s| s.ptx_plan_lowering = 1);
        let planned =
            build_ptx_kernels(&items, &universe, 64, &accel, &schedule).expect("plan gemm lane");
        assert_parity(legacy, planned);
    }

    /// 2026-10-01: a tiny f32 GEMM (64³, naive tier) through the full
    /// parse → expand → normalize → analyze → schedule pipeline — the
    /// tensor family's parity fixture. 2026-10-03 (declared matmul): the
    /// body IS the `matmul!` declaration — the tensor channel follows the
    /// declaration (Rules 23/24), so the fixture declares.
    fn gemm_pipeline() -> (
        Vec<crate::ast::TopLevel>,
        TypeUniverse,
        std::collections::HashMap<String, crate::analysis::accel::AccelEntry>,
        crate::analysis::gpu_schedule::GpuSchedule,
    ) {
        use crate::ast::PropertyValue;
        let src = "import \"std/numeric.bv\";
const M: Int = 64;
const N: Int = 64;
const K: Int = 64;

let i: Int = 0;
let a: Float[4096];
let b: Float[4096];
let y: Float[4096];

async node g [i < M * N][i == M * N] {
    matmul!(a, b, y, M, N, K, i, Float);
    i = i + 1;
    term;
};";
        let parse = |s: &str| {
            let tokens = crate::lexer::tokenize(s).expect("lex");
            crate::parser::Parser::new(tokens, s)
                .parse_program()
                .expect("parse")
        };
        let mut items = parse(src);
        items.extend(parse(
            &std::fs::read_to_string("lib/std/numeric.bv").expect("numeric.bv"),
        ));
        let mut pm = crate::plugin::PluginManager::new();
        crate::plugin::loader::extract_inline_stage_blocks(&mut items, &mut pm);
        crate::plugin::composite::expand_composites(&mut items, &pm).expect("expand");
        let mut universe = TypeUniverse::new();
        crate::backend::spirv::normalizer::normalize(&mut items, &mut universe, 64)
            .expect("normalize");
        // 2026-11-08 (attr plan): policy is the compiler mode, not metadata.
        let accel = crate::analysis::accel::analyze(
            &items,
            Some(&universe),
            Some(crate::analysis::accel::AccelMode::TryAll),
        );
        assert!(
            accel.get("g").map(|e| e.shape.eligible).unwrap_or(false),
            "g is an eligible kernel: {:?}",
            accel.get("g").map(|e| &e.shape.reasons)
        );
        assert!(
            crate::backend::spirv::gemm::GemmPlan::match_stmts(&accel["g"].shape, &items).is_some(),
            "g matches the GEMM structure"
        );
        let schedule = crate::analysis::gpu_schedule::build_schedule(
            &items,
            &accel,
            &Default::default(),
            false,
        );
        (items, universe, accel, schedule)
    }

    /// 2026-10-01 (D14 remainder): the declared `unroll<N>` rides the
    /// opts and the override is DISCLOSED (D2) — a `unroll<2>` node
    /// halves the serial-unroll against the config default's 4 and the
    /// warning names both factors. No modifier = no warning.
    #[test]
    fn declared_unroll_override_warns_and_takes() {
        use crate::ast::PropertyValue;
        let src = "const K: Int = 64;
const M: Int = 64;
let i: Int = 0;
let a: Float[4096];
let y: Float[4096];

unroll<2> async node u [i < M][i == M] {
    let acc: Float = 0.0;
    let m: Int = i / 64;
    foreach k in 0..K {
        acc = acc + a[m * 64 + k];
    }
    y[i] = acc;
    i = i + 1;
    term;
};";
        let tokens = crate::lexer::tokenize(src).expect("lex");
        let items = crate::parser::Parser::new(tokens, src)
            .parse_program()
            .expect("parse");
        let mut universe = TypeUniverse::new();
        crate::backend::spirv::normalizer::normalize(&mut { items.clone() }, &mut universe, 64)
            .expect("normalize");
        // 2026-11-08 (attr plan): policy is the compiler mode, not metadata.
        let accel = crate::analysis::accel::analyze(
            &items,
            Some(&universe),
            Some(crate::analysis::accel::AccelMode::TryAll),
        );
        assert!(
            accel.get("u").map(|e| e.shape.eligible).unwrap_or(false),
            "u is an eligible kernel: {:?}",
            accel.get("u").map(|e| &e.shape.reasons)
        );
        let schedule = crate::analysis::gpu_schedule::build_schedule(
            &items,
            &accel,
            &Default::default(),
            false,
        );
        let (kernels, warnings) =
            build_ptx_kernels(&items, &universe, 64, &accel, &schedule).expect("ptx lane");
        assert!(
            warnings.iter().any(|w| {
                w.contains("unroll<2>") && w.contains("overrides") && w.contains("factor 4")
            }),
            "the D2 disclosure: {warnings:?}"
        );
        // The emission behavior (2 slots x 1 site = 2 loads vs the
        // default 4x's 4) is covered at the emit_general_ptx level
        // (declared_unroll_overrides_the_derived_factor) — the runner
        // kernel's ptx bytes are merged later, in compile.rs.
        assert!(kernels.iter().any(|k| k.name == "u"), "the u kernel emits");
    }

    /// 2026-10-01 (Phase 2.4): the plan arm's gates — a plan built for a
    /// different node, or one whose disjoint-work-item proof failed, must
    /// refuse emission with what/why/fix; a valid plan must emit.
    #[test]
    fn plan_arm_gates_wrong_node_and_missing_proof() {
        let (items, universe, accel, schedule) = sfused_pipeline("16384");
        let reuse = crate::backend::spirv::runner::gated_reuse_map(Some(&schedule));
        let layout = crate::backend::spirv::runner::ssbo_layout(
            &items,
            &universe,
            64,
            &std::collections::HashMap::new(),
            reuse.as_ref(),
        )
        .expect("layout");
        let shape = &accel["sfused"].shape;
        let ctx = GeneralNodeCtx {
            name: "sfused".into(),
            shape,
            program: &items,
            layout: &layout,
            universe: &universe,
            int_bits: 64,
            irr_free: true,
        };
        let consts = module_expr_consts(&items);
        let plan = crate::analysis::kernel_plan::KernelPlan::from_shape(
            "sfused",
            shape,
            &items,
            &consts,
            &crate::analysis::gpu_strategy::GpuHardware::SM86,
        );
        let (kernels, _) = emit_general_node(&ctx, Some(&plan)).expect("valid plan emits");
        assert!(
            kernels.iter().any(|k| k.name == "sfused__partial"),
            "plan arm emits the split primary: {:?}",
            kernels.iter().map(|k| &k.name).collect::<Vec<_>>()
        );
        let mut wrong = plan.clone();
        wrong.node = "other".into();
        let Err(e) = emit_general_node(&ctx, Some(&wrong)) else {
            panic!("a plan built for another node must refuse emission");
        };
        assert!(e.contains("is for node") && e.contains("Fix:"), "{e}");
        let mut unproved = plan.clone();
        unproved.proofs.disjoint_workitems = false;
        let Err(e) = emit_general_node(&ctx, Some(&unproved)) else {
            panic!("a plan without the disjoint-work-item proof must refuse emission");
        };
        assert!(
            e.contains("disjoint-work-item") && e.contains("Fix:"),
            "{e}"
        );
    }

    /// 2026-10-01 (BUGS.md): every concurrent `compile_cubin` call gets
    /// its own workdir — a shared one let one call's cleanup delete
    /// another's in-flight PTX (spurious fallback) or pair input A with
    /// output B.
    #[test]
    fn compile_cubin_workdirs_are_unique_per_call() {
        let mut seen = std::collections::HashSet::new();
        for seq in 0..128u64 {
            assert!(
                seen.insert(cubin_workdir(42, seq)),
                "seq {seq} reused a workdir"
            );
        }
        assert_ne!(cubin_workdir(42, 0), cubin_workdir(43, 0), "pid separates");
    }

    /// 2026-10-01 (BUGS.md): parallel `compile_cubin` calls all succeed —
    /// the clobbering race this pins flaked as ELF-vs-text blob
    /// mismatches in `plan_lowering_parity_with_legacy`. Skips when ptxas
    /// is unavailable (nothing to prove without the toolchain).
    #[test]
    fn compile_cubin_parallel_calls_do_not_clobber_each_other() {
        let ptx = ".version 8.0\n.target sm_86\n.address_size 64\n\
                   .visible .entry main(.param .b64 p) { ret; }\n";
        if compile_cubin(ptx, 64).is_none() {
            return;
        }
        let handles: Vec<_> = (0..8)
            .map(|_| {
                let src = ptx.to_string();
                std::thread::spawn(move || compile_cubin(&src, 64))
            })
            .collect();
        for h in handles {
            let blob = h
                .join()
                .expect("thread")
                .unwrap_or_else(|| panic!("concurrent compile_cubin failed"));
            assert!(blob.starts_with(b"\x7fELF"), "cubin is an ELF image");
        }
    }
}
