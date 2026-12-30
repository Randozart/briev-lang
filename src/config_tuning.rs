// ── Tuning Configuration (plan §8.1 / §8.2, frontend-driven-dispatch) ─
//
// 2026-07-31: Phase 3 — moves hardcoded codegen tuning constants out of the
// compiler into config, so silent x86_64 assumptions never apply to unknown
// targets and per-target/per-program knobs can evolve without recompiling.
//
// Two files:
//   - `config/targets.dbvl` `target.<triple-prefix>` entries → TargetSettings
//     (per-target: float_registers, dense_compute_density, vector_min_width).
//     Looked up by matching the compiler's target_triple PREFIX. An unknown
//     prefix falls back to x86_64 defaults + `warn_unknown_target` so the
//     fallback is never silent.
//   - `config/ir-lowering.dbvl` → IrLoweringSettings (global tuning knobs:
//     arena budget/size, stack threshold, SROA chunking, SSO/SVO caps, inline
//     weight). SSO's 6-byte default is derived from the String handle
//     representation (align 8 − 2 tag bits); the config entry is an override.
//
// 2026-08-03 (Phase 3, data-briev-config plan): both files migrated from TOML
// to the flat .dbvl line-table form, still baked at compile time via include_str!
// and cached with LazyLock.

use std::collections::HashMap;
use std::sync::{LazyLock, OnceLock};

/// Per-target codegen tuning (plan §8.1).
#[derive(Debug, Clone, PartialEq)]
pub struct TargetSettings {
    /// Register-pressure budget for vector-phi promotion.
    pub float_registers: usize,
    /// 2026-10-21 (target-pressure effect shape): FP registers reserved for
    /// the loop accumulator, expression temporaries, and live effect-call
    /// arguments. The effect-shape capability gate is
    /// `float_registers - fp_reserved_temps`: zero disables the escaped shape.
    pub fp_reserved_temps: usize,
    /// 2026-10-21 (effect-carry selection): minimum number of temp-mediated
    /// Float fields that selects the carry shape for a direct loop. Target
    /// config so a different backend/ABI can move the boundary without code.
    pub effect_carry_temp_min: usize,
    /// 2026-10-21 (nested enum layout): maximum inline enum nesting depth.
    /// Beyond this, nested enum payloads consume a boxed handle word.
    pub max_enum_inline_depth: usize,
    /// Cross-float-ops-per-field threshold for the `#11 → #0` downgrade.
    pub dense_compute_density: f64,
    /// Minimum isomorphic-group width for vector-phi promotion.
    pub vector_min_width: usize,
    /// 2026-09-14 (machine-entry plan): the target's ISR mechanism row —
    /// the inference source for mechanism-less `node @ vector` declarations.
    /// None = the target declares no machine-entry convention (hosted).
    pub isr_mechanism: Option<String>,
    /// 2026-10-16 (absolute-limit addendum part 1): the target's per-function
    /// frame ceiling in bytes — a machine fact (x86-64: displacement-cliff
    /// territory; embedded: declared RAM stack). The backend sums every
    /// emitted function's `alloca` sizes exactly and rejects a breach. None =
    /// no declared ceiling (hosted targets without a row field).
    pub frame_limit_bytes: Option<u64>,
    /// 2026-11-18 (W1-B, native-flake root cause): the `-march` CPU target for
    /// the link step. A deployment-target property, not a build-host property:
    /// the ISA a binary runs on is declared per-target, not inherited from the
    /// machine that built it. `None` = no declared march (the link step uses
    /// a conservative default: `x86-64-v3` for x86_64-linux, no march for
    /// cross-compilation). A `--march=<cpu>` CLI flag overrides this.
    pub march: Option<String>,
}

/// Global (target-independent) IR lowering tuning (plan §8.2).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct IrLoweringSettings {
    /// Below this `--optimize-budget`, skip the bump arena (direct malloc).
    pub arena_min_budget: u32,
    /// Initial per-txn bump arena size.
    pub arena_initial_size: u64,
    /// Stack-allocation threshold for transient collections.
    pub stack_threshold: u64,
    /// %StateChunk<N> field cap so SROA can decompose each chunk.
    pub max_fields_per_alloca: usize,
    /// SSO small-string inline payload cap (derived: align 8 − 2 tag bits).
    pub sso_max_bytes: usize,
    /// SVO small-vector inline element cap.
    /// Weighted body-cost threshold for callable-txn auto-inline.
    pub callable_inline_weight_threshold: u32,
    /// 2026-10-16 (cpp-vs-briev P1, flaw 1): aggregate zero-init at or above
    /// this byte size lowers to `llvm.memset` instead of a single
    /// `store [N x T] zeroinitializer` — multi-megabyte aggregate stores
    /// crashed LLVM 17's X86 instruction selector (Otto Westerlund's
    /// global-Float-array probe) and are pathological at any LLVM version.
    pub aggregate_zero_init_memset_bytes: usize,
    /// 2026-10-16 (cpp-vs-briev P2, flaw 2): weighted body-cost threshold for
    /// the reactive node-txn auto-inline. Bodies above it lose the
    /// unconditional `alwaysinline` (the whole-program-inlined-into-one-
    /// function shape LLVM 17's greedy regalloc segfaults on); LLVM's own
    /// inliner still inlines where profitable. Measured derivation
    /// (2026-10-16, results file "absolute-limit instrumentation"): the
    /// largest known-healthy node weighs ~510 (bisected; stays alwaysinline,
    /// emission byte-identical); the lowest known-crashing shape ~1460
    /// (LLVM 17 greedy-RA defect, BUGS.md ledger). 600 = 1460/2.4 safety,
    /// inside the healthy/crashing gap. The RA-knee sweep
    /// (benchmarks/ra_knee_sweep.sh) shows clang 23 compile cost is linear
    /// through 51k weight — this valve guards only the ledgered defect and
    /// retires with it (floor toolchain > 17).
    pub node_inline_weight_threshold: u32,
    /// Accel auto-tuning probe: full-map runs per lane (Phase 7).
    pub accel_probe_k: u64,
    /// Accel probe output-equality tolerance (relative per element).
    pub accel_probe_tolerance: f64,
    /// Accel probe commit margin: GPU must beat CPU by 1 + margin.
    pub accel_probe_margin: f64,
    /// 2026-08-31 (VITRIOL GEMM comparison O1): SPIR-V kernel foreach
    /// unroll factor for constant trip counts (0 disables unrolling).
    pub spirv_unroll: u32,
    /// 2026-09-14 (gpu_schedule Phase 3): device slot reuse for dead arrays
    /// (a later array aliases an earlier dead array's projection offset).
    /// OFF by default: the generated runner packs ALL state fields per kernel
    /// launch, so an aliased slot would be overwritten by the field that no
    /// longer holds its live value. Enable only after per-kernel field
    /// packing lands (each kernel's table = its touched set).
    pub gpu_schedule_buffer_reuse: bool,
    /// 2026-09-15 (Phase 4b): use the smem-STAGED fused attention emitter
    /// (coalesced fills + smem fragments) instead of the direct-load mma
    /// kernel. Measured 3.9× SLOWER (the full-width staging crushes
    /// occupancy; the per-step barriers serialize) — experimental until a
    /// small multi-stage pipeline lands.

    /// 2026-09-01 (plan 2026-09-01-cooperative-row-kernels): cooperative row
    /// kernels (lane-strided accumulation + OpGroupNonUniformFAdd). OFF by
    /// default: the emitted kernel passes spirv-val and the minimal subgroup
    /// probe verifies on device, but the full GEMV integration produced
    /// wrong rows on the RTX 3060 — re-enable after the integration bug is
    /// root-caused (see the plan's outcome section).
    pub spirv_row_cooperative: bool,
    /// 2026-09-01 (plan 2026-09-01-m2-tensor-cores): lower Float16-operand
    /// GEMMs to VK_KHR_cooperative_matrix tensor-core fragments (fp16 in,
    /// fp32 accumulate). Build-time choice: the TARGET device must expose
    /// the extension, else the runtime falls back to CPU for that blob —
    /// the exact tiled kernel stays available with the knob off.
    pub spirv_coopmat: bool,
    /// 2026-09-02 (plan 2026-09-02-tensor-tier-run, B-reuse rung): tile-ROWS
    /// (16-row strips) per coopmat workgroup. R > 1 loads each B fragment
    /// once and reuses it across R A fragments — B DRAM traffic ÷ R (the
    /// tensor tier is B-traffic-bound: 10.5 GB total ≈ 29 ms floor at
    /// ~360 GB/s; measured min 41 ms at R=1). A/B history (RTX 3060,
    /// 4096³, all rel 2.442e-04): with unlocked clocks R=4 was bimodal
    /// (9.9ms boost-mode / 70ms idle-downclock mode — the GPU dropped to
    /// 139MHz between fence-waited launches; GPU_IDLE throttle flags, not
    /// thermal). After LOCKING clocks (`nvidia-smi -lgc 1800,1837 -pm 1`,
    /// user-run 2026-09-02), R=4 is stable: unfed mins 9.56-9.78ms =
    /// **14.3 TFLOP/s, 1.14× the ggml anchor** — R=4 is the default.
    /// Deployment note: fed/bursty both hold with locked clocks; without
    /// the lock, bursty callers should prefer R=2 (stable 13.3ms) or feed
    /// the queue. Capped at 8: R=16 was slower AND miscomputed on device
    /// (VERDICT: rejected — suspected coopmat fragment spill past 256
    /// acc regs/lane). Shapes not divisible by 16R clamp down the
    /// power-of-two ladder (kernel + runner share the clamp).
    pub spirv_coopmat_tile_rows: u32,
    /// 2026-09-02 (plan 2026-09-02-image-and-dehashtag, revised): image
    /// storage strategy — realize texel-formatted write buffers as device
    /// storage images when the kernel's index math yields dimensions.
    /// Opt-in until measured (coopmat precedent).
    pub spirv_image_storage: bool,
    /// 2026-09-02 (plan 2026-09-02-cuda-race B3): the FP16-accumulate
    /// tensor tier — coopmat<f16> accumulators (Ampere double-pumped mma,
    /// 2x the FP32-acc ceiling). SEPARATE numerics tier: gate rel <= 1e-2
    /// vs the f32-acc tier (the default + correctness reference).
    pub spirv_coopmat_f16acc: bool,
    /// 2026-09-02 (plan 2026-09-02-cuda-race B2): subgroups per tensor-tier
    /// workgroup. S=1 (default) = one 32-lane warp per workgroup (16k
    /// workgroups of 32 lanes underfill the 3060's 28 SMs); S>1 packs S
    /// subgroups per workgroup, each owning its own tile_n slice via the
    /// SubgroupId builtin — fewer, fatter workgroups.
    pub spirv_coopmat_subgroups: u32,
    /// 2026-09-04 (perf-blocks plan): smem double-buffer staging for the
    /// tensor tier. 1 (default) = Workgroup staging arrays + coopmat loads
    /// from smem; 0 = direct SSBO coopmat loads (pre-smem form). A/B lever
    /// for the staging experiment. (The dbvl declared this key since the
    /// smem commit but no setting consumed it — dead-knob fix.)
    pub spirv_coopmat_smem: bool,
    /// 2026-09-04 (beyond-coopmat Stage 1, D3): the smem fill pairs the
    /// per-element half loads/stores into u32 loads/stores (adjacent flats
    /// = adjacent DRAM halves = adjacent smem slots). Halves the fill's
    /// instruction count — the fill is ~8× the mma instruction volume.
    /// 0 = scalar half fill (the historical form).
    pub spirv_coopmat_fill_pairs: bool,
    /// 2026-09-04 (beyond-coopmat Stage 1, D3b): the paired fill iterates
    /// f16×4 quads — two v2f16 loads/stores per loop iteration (half the
    /// pairs-mode instruction count again). Requires fill_pairs (same
    /// v2f16 member view). 0 = pairs-mode loop shape.
    pub spirv_coopmat_fill_quad: bool,
    /// 2026-09-04 (beyond-coopmat Stage 1, D2): the smem refill's DRAM
    /// loads issue into registers during the mma phase; the smem stores
    /// happen after the first barrier. Requires fill_pairs. 0 = fused
    /// post-barrier refill.
    pub spirv_coopmat_fill_prefetch: bool,
    /// 2026-09-05 (beyond-coopmat Stage 1, D5): rotate each workgroup's
    /// K-panel start (wgid % 8 buckets) so co-resident workgroups'
    /// fill/mma barrier phases desynchronize — the anti-phase-locking
    /// lever. Output values are order-independent (each tile sums all
    /// K panels; only the f16 rounding walk changes).
    pub spirv_coopmat_stagger: bool,
    /// 2026-09-04 (beyond-coopmat Stage 1, D1): panels per double-buffer
    /// stage — 2 halves the barrier count per panel and doubles the mma
    /// per barrier pair. Falls back to 1 when (K/16) is odd (the tail
    /// pair would double-count a clamped panel).
    pub spirv_coopmat_panels_per_stage: u32,
    /// 2026-09-10 (PTX tier, f16-acc contract): the mw tensor kernel's mma
    /// accumulates in f16x2 pairs with an 8-kstep chunk promotion into the
    /// f16 y tile via CTA-private read-modify-write (y zeroed by the kernel
    /// prologue). Numerics: f16 rounding per chunk, f32 across chunks —
    /// tier gate 1e-2 (the f32-acc default keeps the 5e-3 gate). 0 =
    /// f32-acc (historical form).
    pub ptx_tensor_f16acc: bool,
    /// 2026-09-13 (E5a, plan 2026-09-11-ptx-mma-issue-ceiling): f16-acc
    /// cross-kstep B-fragment lookahead — mma consumes a register B set
    /// prefetched after the previous iteration's barrier.
    /// **REJECTED on-device (2026-09-13):** −2.7% at 4096³ (34.5 vs 35.5),
    /// −3% at 2048³, −5% at 8192³, interleaved A/B ×3-4. The tail prefetch
    /// is NOT earlier in the dependency chain than the E4a in-kstep cluster
    /// (mma of kstep s+1 still waits ~fill-issue + A-lds past the B lds),
    /// and the +8 regs (79 natural) drop 4→3 CTAs/SM — the occupancy-
    /// heals-fills effect dominates, worst where fills matter most (8192³).
    /// Kept default-off as the reference implementation + instrument for
    /// deeper-pipeline (stages≥3 / k32) variants where the dependency
    /// distance argument changes. 0 = the E4a cluster schedule (ship path).
    pub ptx_tensor_b_lookahead: bool,
    /// 2026-09-13 (E5b): B smem-region bank de-phase — the B stage region
    /// starts `pad` bytes past the A stages' end (32B shifts the phase by 8
    /// of the 32 smem banks while keeping 16B ldmatrix alignment), so A and
    /// B ldmatrix from co-resident warps stop contending for the same bank
    /// groups. Costs pad·stages bytes of smem. 0 = the historical aligned
    /// layout.
    pub ptx_tensor_bsmem_pad: u32,
    /// 2026-09-13 (E6 P3, plan 2026-09-13-e6-ampere-doctrine-stages-and-
    /// kdepth): ksteps per smem stage — the fill+wait+bar cadence fires
    /// every kps-th 16-k kstep instead of every kstep, halving the E1d
    /// fill-rhythm cost per FLOP at unchanged register pressure. Stage
    /// buffers are kps× larger (32KB at kps=2 → 3 CTAs/SM). Eligibility
    /// gate: k % (16·kps) == 0 (no partial-stage fills). 1 = the
    /// historical per-kstep cadence.
    pub ptx_tensor_ksteps_per_stage: u32,
    /// 2026-09-14 (parity probe P1, plan 2026-09-14-parity-stages3-and-fill-
    /// instrument): smem pipeline depth. stages=3 (24KB, 4 CTAs/SM at the
    /// (2,4)@256T f16acc tile) is the CUTLASS sm80 default and the one
    /// deeper-pipeline point that does NOT cost a CTA slot — measured
    /// +1.0-1.8% vs stages=2 at every large square shape (correctness
    /// signatures identical). 0 = auto (f16acc → 3, f32 → 4); other values
    /// override (only 2 and 3 are valid — see the generator assert).
    pub ptx_tensor_stages: u32,
    /// 2026-09-30 (stage-5 5b, plan 2026-09-30-stage5b-cuda-gemm-s5): fill
    /// diagnostic instrument. Skips selected K-loop cooperative fills of the
    /// mw kernel (the prologue still fills stage 0 once), keeping ldmatrix +
    /// mma + barriers — timing-only (output garbage). Isolates the smem-fed
    /// mma ceiling (E7b semantics) and separates the A vs B fill cost.
    /// 0 = off (byte-identical); 1 = skip A+B fills; 2 = skip A only;
    /// 3 = skip B only; 4 = fills ON but the wait_group/membar/bar.sync
    /// suppressed (isolates the wait+barrier cost from the fill-byte cost).
    pub ptx_tensor_nofill: u32,
    /// 2026-10-01 (5a lever 2 probe, the nofill precedent): skip a
    /// deferred-region pass for the wall-split measurement. 1 = skip
    /// pass A (max), 2 = skip pass B (accumulate). WRONG numerics by
    /// design — timing evidence only, default 0.
    pub ptx_deferred_skip_pass: u32,
    /// 2026-10-01 (5a lever 2, second half): the FUSED online j loop —
    /// one sweep (dot, running max + rescale, p, l, acc) replacing the
    /// two passes. DEFAULT 1 (the A/B measured 2.77×: 320.2 → 72.5 µs
    /// p50 at the decode geometry; the m3 harness + softmax fixtures
    /// PASS both lanes at pre-change residuals). 0 = the two-pass form
    /// (the A/B fallback).
    pub ptx_deferred_online: u32,
    /// 2026-09-30 (stage-5 5b Phase 2'): tensor-GEMM CTA rasterization
    /// order. The kernel is DRAM-bound on operand re-reads (A re-read per
    /// n-tile, B per m-tile); the CTA launch order decides which operand
    /// stays L2-resident. 0 = row-major (ship: `ctaid = m_cta·n_tiles +
    /// n_cta`, concurrent CTAs share A) ; 1 = column-major (share B).
    pub ptx_gemm_grid_order: u32,
    /// 2026-09-30 (stage-5 5b Phase 2''): force the tensor-GEMM CTA tile
    /// `(mw × nw)` warps, bypassing the shape-strategy model. 0 = auto
    /// (ship). Diagnostic for re-measuring the tile/occupancy trade under
    /// the DRAM-bound reframe (the E-series rejected big tiles under a
    /// compute-bound assumption). Both must be nonzero to take effect; the
    /// M/N divisibility guard still applies.
    pub ptx_tensor_force_mw: u32,
    pub ptx_tensor_force_nw: u32,
    /// 2026-09-13 (E8a, plan 2026-09-13-e7-persistent-tiles-and-e8-warp-spec):
    /// warp specialization — the CTA grows to 10 warps (8 consumers keep the
    /// exact ship compute + y pass; 2 producer warps run the cp.async fill
    /// pipeline), CTAs synchronize through named barriers F=1/C=2 instead of
    /// the full-CTA per-kstep bar. The E7b ladder puts the prize at 3.5-7 TF
    /// (no-fill 46.2 vs ship 35.5, perfect-fill bound 42.5). Occupancy: 64
    /// regs × 320T = 3 CTAs/SM — the E-series tax the prototype must beat.
    /// f16acc-only; requires stages=2, kps=1, no lookahead. 0 = the
    /// cooperative-fill ship schedule.
    pub ptx_tensor_warp_spec: bool,
    /// 2026-09-19 (serial-loop unroll, plan flash-decode-gate): unroll
    /// factor for serial reduction foreach loops in the general PTX
    /// emitter (the work-item-decomposed shape — pv/qk attention kernels).
    /// Running byte pointers + N independent load registers per site; the
    /// serial accumulation order is preserved exactly. Measured on pv at
    /// bitnet geometry (RTX 3060): 212 -> 153 µs at N=4, 146 µs at N=8 —
    /// the second 4× of MLP buys ~5%, so 4 is the default. 0/1 disables.
    pub ptx_serial_unroll: u32,
    /// 2026-09-19 (M1 warp-sliced reductions, plan general-machinery):
    /// long serial reduction loops split across the block's 4 warps with
    /// a shared-memory partial merge (P1 block-per-workitem dispatch).
    /// Measured lever for latency-bound serial chains (pv 98 -> ~55 us
    /// expected at bitnet geometry). false keeps the 1-wide/unrolled
    /// serial form.
    pub ptx_warp_slice: bool,
    /// 2026-09-30 (stage-5 5c, plan 2026-09-30-stage5-re-rank-and-5c):
    /// smallest reduction span the warp-slice detector/emitter splits
    /// (was the hardcoded 512 shared by both sites). Tuning knee — M1
    /// record `docs/plans/2026-09-19-general-machinery.md`. Clamped
    /// 0..=65536.
    pub ptx_warp_slice_min_span: u32,
    /// 2026-09-30 (stage-5 5c): warps per block for warp-sliced
    /// reductions (was the hardcoded 4). Geometry derives from it:
    /// block threads = warps*32, slice quarter = span/warps, smem
    /// partials = warps*4 bytes; warp=32 and the f32 slot stay backend
    /// hardware facts. Clamped 1..=8 (block ≤ 256 threads).
    pub ptx_warp_slice_warps: u32,
    /// 2026-09-19 (M1-finish): the deferred-softmax region lowering
    /// (head-mapped 2-pass node → 1024-thread warp-sliced kernel). 2026-09-20:
    /// NaN bugs fixed (m_init negation, dot-body inlining, l butterfly, acc
    /// merge offset, scratch register) — bit-accurate at 198 µs on the
    /// flash2p fixture; dispatch requires the M2 frontend proof
    /// (`KernelShape.deferred_normalize`). Default off pending a perf A/B.
    pub ptx_deferred_region: bool,
    /// 2026-09-30 (general reduction-split, plan
    /// 2026-09-30-general-reduction-split.md): split an underfilled
    /// deferred-region reduction across `S` CTAs (the general underfill
    /// estimator) + a combine pass. 0 = off (S = 1, ship). 1 = auto (use
    /// `gpu_strategy::reduction_split_factor`).
    pub ptx_deferred_split: u32,
    /// 2026-10-01 (KernelPlan Phase 2, plan
    /// 2026-09-30-kernel-plan-and-per-target-lowering.md §7/§8): the
    /// strangler switch for per-target lowering — 1 = lower general-family
    /// nodes through `backend::gpu_lowering` (plan-routed, proof-gated),
    /// 0 = the legacy inline path. Default 0 until parity licenses the
    /// flip; per-node, not global behaviour.
    pub ptx_plan_lowering: u32,
    /// 2026-10-01 (KernelPlan Phase 2, plan §7/§12 item 5): the SPIR-V
    /// lane's strangler switch — 1 = lower every eligible node through
    /// `backend::gpu_lowering::SpirvLowering`, 0 = the legacy inline
    /// path. Default 0 until parity licenses the flip.
    pub spirv_plan_lowering: u32,
    /// 2026-09-11 (cubin shipping): compile the emitted PTX through offline
    /// ptxas and ship cubin bytes as the kernel blob. The driver JIT is
    /// avoided entirely: its CU_JIT_MAX_REGISTERS is ignored (166 vs the
    /// requested 128 → 1 CTA/SM, −27%), it rejects the `.maxnreg` directive
    /// text, and its internal compiler state wedges after fault storms.
    /// ptxas lookup: `$TRITON_PTXAS`, PATH, then the triton install layout.
    /// ptxas unavailable or failing → PTX-text fallback (JIT path).
    pub ptx_emit_cubin: bool,
    /// 2026-09-07 (single-buffer rung): smem stages per buffer — 1 halves
    /// the smem footprint (2× the resident WGs/SM at 48KB) at the cost of
    /// a strictly serial fill→mma pipeline per workgroup. 2 = the
    /// historical double-buffer. The fill is barrier-serialized either
    /// way, so the spare stage buys no overlap — only smem it occupies.
    pub spirv_coopmat_stages: u32,
    /// CIRCT: state arrays at/above this depth default to the seq.firmem
    /// memory macro (below: register files). 2026-08-25, seq-firmem plan.
    pub firmem_min_depth: usize,
    /// CIRCT: max distinct read sites per mem-lowered array (macro ports).
    pub firmem_max_ports: usize,
    /// CIRCT FSM clock frequency in Hz — converts time-unit watchdog bounds
    /// (`within 10ms`) to cycle counts. 0 = unset: time-unit watchdogs stay
    /// capability errors. 2026-08-26.
    pub clock_hz: u64,
}

/// Enforcement policy for `axiom`-declared authority (plan 2026-08-26).
/// Config: config/axioms.dbv `policy` key (allow | warn | deny).
/// The `.s` strict report always renders the full axiom ledger regardless of
/// this setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AxiomPolicy {
    /// Accepted; one info line per site in the warnings stream.
    Allow,
    /// Accepted; a prominent warning naming every site rides alongside.
    Warn,
    /// Any axiom site is a hard error: prove it or remove the shortcut.
    Deny,
}

impl AxiomPolicy {
    /// Parse from a string, defaulting to Allow on unknown values.
    pub fn from_str_loose(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "warn" => AxiomPolicy::Warn,
            "deny" => AxiomPolicy::Deny,
            _ => AxiomPolicy::Allow,
        }
    }
}

/// Global axiom-policy vocabulary (plan 2026-08-26).
#[derive(Debug, Clone)]
pub struct AxiomSettings {
    pub policy: AxiomPolicy,
}

/// Defaults: allow.
const DEFAULT_AXIOM_SETTINGS: AxiomSettings = AxiomSettings {
    policy: AxiomPolicy::Allow,
};

/// Cached axiom settings (baked config/axioms.dbv).
static AXIOM_SETTINGS: LazyLock<AxiomSettings> = LazyLock::new(load_axioms);

/// Return the global axiom settings.
pub fn axiom_settings() -> &'static AxiomSettings {
    &AXIOM_SETTINGS
}

/// x86_64 defaults — also the fallback for unknown target prefixes.
pub const DEFAULT_TARGET_SETTINGS: TargetSettings = TargetSettings {
    float_registers: 16,
    fp_reserved_temps: 4,
    effect_carry_temp_min: 3,
    max_enum_inline_depth: 2,
    dense_compute_density: 4.0,
    vector_min_width: 4,
    isr_mechanism: None,
    frame_limit_bytes: None,
    // 2026-11-18 (W1-B): no declared march in the default — the link step
    // falls back to a conservative per-triple default (x86-64-v3 for
    // x86_64-linux). Targets that want a specific ISA declare it in
    // config/targets.dbvl (field 8).
    march: None,
};

const DEFAULT_IR_LOWERING: IrLoweringSettings = IrLoweringSettings {
    arena_min_budget: 128,
    arena_initial_size: 65536,
    stack_threshold: 4096,
    max_fields_per_alloca: 15,
    sso_max_bytes: 6,
    callable_inline_weight_threshold: 40,
    aggregate_zero_init_memset_bytes: 4096,
    node_inline_weight_threshold: 600,
    accel_probe_k: 2,
    accel_probe_tolerance: 0.0001,
    accel_probe_margin: 0.05,
    spirv_unroll: 16,
    gpu_schedule_buffer_reuse: false,
    spirv_row_cooperative: false,
    spirv_coopmat: false,
    spirv_coopmat_tile_rows: 4,
    spirv_image_storage: false,
    spirv_coopmat_f16acc: false,
    spirv_coopmat_subgroups: 1,
    spirv_coopmat_smem: true,
    spirv_coopmat_fill_pairs: false,
    spirv_coopmat_fill_quad: false,
    spirv_coopmat_fill_prefetch: false,
    spirv_coopmat_stagger: false,
    spirv_coopmat_panels_per_stage: 2,
    ptx_tensor_f16acc: false,
    ptx_tensor_b_lookahead: false,
    ptx_tensor_bsmem_pad: 0,
    ptx_tensor_ksteps_per_stage: 1,
    ptx_tensor_stages: 0,
    ptx_tensor_nofill: 0,
    ptx_deferred_skip_pass: 0,
    ptx_deferred_online: 1,
    ptx_gemm_grid_order: 0,
    ptx_tensor_force_mw: 0,
    ptx_tensor_force_nw: 0,
    ptx_tensor_warp_spec: false,
    ptx_serial_unroll: 4,
    ptx_warp_slice: false,
    ptx_warp_slice_min_span: 512,
    ptx_warp_slice_warps: 4,
    ptx_deferred_region: false,
    ptx_deferred_split: 0,
    ptx_plan_lowering: 0,
    spirv_plan_lowering: 0,
    ptx_emit_cubin: true,
    spirv_coopmat_stages: 1,

    firmem_min_depth: 64,
    firmem_max_ports: 4,
    clock_hz: 0,
};

/// Per-target-prefix tuning tables, keyed by triple prefix (e.g. "x86_64").
static TARGET_SETTINGS: LazyLock<HashMap<String, TargetSettings>> =
    LazyLock::new(load_target_settings);

/// Global IR-lowering tuning (baked config/ir-lowering.toml).
static IR_LOWERING: LazyLock<IrLoweringSettings> = LazyLock::new(load_ir_lowering);

/// 2026-09-11: `--config-dir` runtime override (same pattern as the targets
/// config). 2026-09-30 (D30): also patched by the `###` module-config block,
/// AFTER the dir install — block > dir > default. Each generation is a fully
/// formed, never-mutated settings leaked via `install_ir_lowering`; the
/// atomic swap means readers always see one complete generation (the CLI is
/// single-threaded; tests use the pure `*_to` APIs and never install).
static IR_LOWERING_OVERRIDE: std::sync::atomic::AtomicPtr<IrLoweringSettings> =
    std::sync::atomic::AtomicPtr::new(std::ptr::null_mut());

thread_local! {
    static MODULE_IR_LOWERING: std::cell::Cell<Option<&'static IrLoweringSettings>> =
        const { std::cell::Cell::new(None) };
}

/// 2026-11-30: a separately compiled import inherits the active settings.
/// Its module config stays scoped to that compilation, including error exits.
pub fn with_module_ir_lowering<T>(compile: impl FnOnce() -> T) -> T {
    struct Restore(Option<&'static IrLoweringSettings>);
    impl Drop for Restore {
        fn drop(&mut self) {
            MODULE_IR_LOWERING.set(self.0);
        }
    }

    let inherited = ir_lowering();
    let _restore = Restore(MODULE_IR_LOWERING.replace(Some(inherited)));
    compile()
}

/// The effective IR-lowering settings: the installed override generation,
/// or the baked-in default.
pub fn ir_lowering() -> &'static IrLoweringSettings {
    if let Some(settings) = MODULE_IR_LOWERING.get() {
        return settings;
    }
    let ptr = IR_LOWERING_OVERRIDE.load(std::sync::atomic::Ordering::Acquire);
    if ptr.is_null() {
        &IR_LOWERING
    } else {
        // SAFETY: the pointer came from Box::into_raw in install_ir_lowering
        // and is never freed or mutated in place — every install leaks a new
        // immutable generation, so the reference is valid for 'static.
        unsafe { &*ptr }
    }
}

/// Install a new settings generation (leak-on-swap; see IR_LOWERING_OVERRIDE).
/// `pub(crate)` (2026-10-01): the Phase-2.4 strangler parity tests install
/// the plan-lowering flags for the duration of one build and restore them
/// on drop — no production caller.
pub(crate) fn install_ir_lowering(settings: IrLoweringSettings) {
    let ptr = Box::into_raw(Box::new(settings));
    IR_LOWERING_OVERRIDE.store(ptr, std::sync::atomic::Ordering::Release);
}

/// 2026-10-01 (Phase-2.4 strangler parity tests): apply a settings edit
/// for one test's duration; Drop restores the full previous generation.
/// 2026-10-25: serialize settings windows. Tests run in parallel, and a
/// competing guard can change ptx_plan_lowering/deferred_split between the
/// legacy and planned arms (CI-only node-count flake). Reentrant so one test
/// can install nested guards on the same thread.
#[cfg(not(target_arch = "wasm32"))]
static SETTINGS_TEST_LOCK: LazyLock<parking_lot::ReentrantMutex<()>> =
    LazyLock::new(|| parking_lot::ReentrantMutex::new(()));
#[cfg(not(target_arch = "wasm32"))]
pub(crate) struct SettingsGuard(
    IrLoweringSettings,
    parking_lot::ReentrantMutexGuard<'static, ()>,
);

#[cfg(not(target_arch = "wasm32"))]
impl SettingsGuard {
    pub(crate) fn install_with(edit: impl FnOnce(&mut IrLoweringSettings)) -> Self {
        let lock = SETTINGS_TEST_LOCK.lock();
        let prev = *ir_lowering();
        let mut s = prev;
        edit(&mut s);
        install_ir_lowering(s);
        Self(prev, lock)
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Drop for SettingsGuard {
    fn drop(&mut self) {
        install_ir_lowering(self.0);
    }
}

/// 2026-10-19 (contract tiers, Option 1 — plan
/// 2026-10-19-contract-tiers-and-regularity.md): the call-site contract
/// gate's ROLLOUT STAGE. `Allow` (default, migration stage) = the gate
/// computes verdicts but rejects nothing; `Warn` = each refuted/unproven
/// site announces itself on stderr; `Deny` = the Option-1 end state —
/// refuted and unproven contracted call sites are compile errors. This is
/// the compiler's own migration stage (the IrrPolicy precedent), not a
/// per-call-site escape hatch: the flip to `deny` is a config commit once
/// the stdlib contract migration lands (90 contracted fns / 23k sites
/// censused 2026-10-19).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContractGatePolicy {
    Allow,
    Warn,
    Deny,
}

static CONTRACT_GATE_POLICY: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

// 2026-10-20: a thread-local override for tests and scoped checks. The global policy is
// process-wide; tests that exercise the deny stage run in parallel with the
// conformance sweep, and a leak would fail unrelated sources (observed with
// `.smoke/eq_demo.bv`). The thread-local keeps a test's window to its own
// thread — no mutex, no cross-test contamination.
thread_local! {
    static CONTRACT_GATE_POLICY_TL: std::cell::Cell<Option<ContractGatePolicy>> =
        const { std::cell::Cell::new(None) };
}

/// The effective gate policy: thread-local override (tests), else the global
/// (0 = Allow, 1 = Warn, 2 = Deny).
pub fn contract_gate_policy() -> ContractGatePolicy {
    if let Some(p) = CONTRACT_GATE_POLICY_TL.with(|c| c.get()) {
        return p;
    }
    match CONTRACT_GATE_POLICY.load(std::sync::atomic::Ordering::Acquire) {
        1 => ContractGatePolicy::Warn,
        2 => ContractGatePolicy::Deny,
        _ => ContractGatePolicy::Allow,
    }
}

/// 2026-12-30: a project can strengthen this synchronous check only.
/// Restore even a nested caller's exact override, including on unwind.
pub(crate) fn with_strict_contract_gate<T>(check: impl FnOnce() -> T) -> T {
    struct Restore(Option<ContractGatePolicy>);
    impl Drop for Restore {
        fn drop(&mut self) {
            install_thread_local_contract_gate_policy(self.0);
        }
    }
    let _restore =
        Restore(CONTRACT_GATE_POLICY_TL.with(|slot| slot.replace(Some(ContractGatePolicy::Deny))));
    check()
}

/// Set (or clear) the calling thread's policy override — the test seam for
/// the deny stage. Never touches other threads.
pub fn install_thread_local_contract_gate_policy(policy: Option<ContractGatePolicy>) {
    CONTRACT_GATE_POLICY_TL.with(|c| c.set(policy));
}

pub fn install_contract_gate_policy(policy: ContractGatePolicy) {
    let v = match policy {
        ContractGatePolicy::Allow => 0u8,
        ContractGatePolicy::Warn => 1,
        ContractGatePolicy::Deny => 2,
    };
    CONTRACT_GATE_POLICY.store(v, std::sync::atomic::Ordering::Release);
}

/// 2026-09-30 (D30): how the module treats a site-local `irr` (D29).
/// `Allow` (default) = silent suppression; `Warn` = each use announces
/// itself; `Deny` = any `irr` is a compile error. Warnings-only policy —
/// errors are never silenceable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IrrPolicy {
    Allow,
    Warn,
    Deny,
}

/// 2026-09-30 (D30): the result of applying a `###` module-config block.
#[derive(Debug)]
pub struct ModuleConfigApplied {
    /// The patched settings (block > base precedence, per key).
    pub settings: IrLoweringSettings,
    /// The applied overrides, sorted by key, `key=value` rendered.
    pub keys: Vec<String>,
    /// The module's `irr` policy (`warn:` row; Allow when absent).
    pub irr_policy: IrrPolicy,
}

/// 2026-09-30 (D30): every `ir-lowering` key the compiler consumes, with its
/// row kind for `render_ir_lowering`. The `###` block validates its keys
/// against this list (unknown = error); the `render_parse_roundtrip` test
/// keeps this table and `parse_ir_lowering` in lockstep.
const IR_LOWERING_KEYS: &[(&str, bool)] = &[
    ("arena_min_budget", false),
    ("circt.firmem_min_depth", false),
    ("circt.firmem_max_ports", false),
    ("circt.clock_hz", false),
    ("arena_initial_size", false),
    ("stack_threshold", false),
    ("max_fields_per_alloca", false),
    ("sso_max_bytes", false),
    ("callable_inline_weight_threshold", false),
    ("aggregate_zero_init_memset_bytes", false),
    ("node_inline_weight_threshold", false),
    ("accel_probe_k", false),
    ("accel_probe_tolerance", true),
    ("accel_probe_margin", true),
    ("spirv_unroll", false),
    ("gpu_schedule_buffer_reuse", false),
    ("spirv_row_cooperative", false),
    ("spirv_coopmat", false),
    ("spirv_coopmat_tile_rows", false),
    ("spirv_image_storage", false),
    ("spirv_coopmat_f16acc", false),
    ("spirv_coopmat_subgroups", false),
    ("spirv_coopmat_smem", false),
    ("spirv_coopmat_fill_pairs", false),
    ("spirv_coopmat_fill_quad", false),
    ("spirv_coopmat_fill_prefetch", false),
    ("spirv_coopmat_stagger", false),
    ("spirv_coopmat_panels_per_stage", false),
    ("spirv_coopmat_stages", false),
    ("ptx_tensor_f16acc", false),
    ("ptx_tensor_b_lookahead", false),
    ("ptx_tensor_bsmem_pad", false),
    ("ptx_tensor_ksteps_per_stage", false),
    ("ptx_tensor_stages", false),
    ("ptx_tensor_nofill", false),
    ("ptx_deferred_skip_pass", false),
    ("ptx_deferred_online", false),
    ("ptx_gemm_grid_order", false),
    ("ptx_tensor_force_mw", false),
    ("ptx_tensor_force_nw", false),
    ("ptx_tensor_warp_spec", false),
    ("ptx_serial_unroll", false),
    ("ptx_warp_slice", false),
    ("ptx_warp_slice_min_span", false),
    ("ptx_warp_slice_warps", false),
    ("ptx_deferred_region", false),
    ("ptx_deferred_split", false),
    ("ptx_plan_lowering", false),
    ("spirv_plan_lowering", false),
    ("ptx_emit_cubin", false),
];

/// 2026-09-30 (D30): render every known key of `s` as `.dbvl` rows (the
/// inverse image of `parse_ir_lowering`). Values are emitted raw — the
/// parser re-applies its clamps, which are idempotent on parsed values.
fn render_ir_lowering(s: &IrLoweringSettings, skip: &[String]) -> String {
    let mut rows: Vec<(&str, String)> = Vec::new();
    let mut push = |k: &'static str, v: String| {
        if !skip.iter().any(|sk| sk == k) {
            rows.push((k, v));
        }
    };
    let b = |v: bool| if v { "1".to_string() } else { "0".to_string() };
    push("arena_min_budget", s.arena_min_budget.to_string());
    push("circt.firmem_min_depth", s.firmem_min_depth.to_string());
    push("circt.firmem_max_ports", s.firmem_max_ports.to_string());
    push("circt.clock_hz", s.clock_hz.to_string());
    push("arena_initial_size", s.arena_initial_size.to_string());
    push("stack_threshold", s.stack_threshold.to_string());
    push("max_fields_per_alloca", s.max_fields_per_alloca.to_string());
    push("sso_max_bytes", s.sso_max_bytes.to_string());
    push(
        "callable_inline_weight_threshold",
        s.callable_inline_weight_threshold.to_string(),
    );
    push(
        "aggregate_zero_init_memset_bytes",
        s.aggregate_zero_init_memset_bytes.to_string(),
    );
    push(
        "node_inline_weight_threshold",
        s.node_inline_weight_threshold.to_string(),
    );
    push("accel_probe_k", s.accel_probe_k.to_string());
    push("accel_probe_tolerance", s.accel_probe_tolerance.to_string());
    push("accel_probe_margin", s.accel_probe_margin.to_string());
    push("spirv_unroll", s.spirv_unroll.to_string());
    push("gpu_schedule_buffer_reuse", b(s.gpu_schedule_buffer_reuse));
    push("spirv_row_cooperative", b(s.spirv_row_cooperative));
    push("spirv_coopmat", b(s.spirv_coopmat));
    push(
        "spirv_coopmat_tile_rows",
        s.spirv_coopmat_tile_rows.to_string(),
    );
    push("spirv_image_storage", b(s.spirv_image_storage));
    push("spirv_coopmat_f16acc", b(s.spirv_coopmat_f16acc));
    push(
        "spirv_coopmat_subgroups",
        s.spirv_coopmat_subgroups.to_string(),
    );
    push("spirv_coopmat_smem", b(s.spirv_coopmat_smem));
    push("spirv_coopmat_fill_pairs", b(s.spirv_coopmat_fill_pairs));
    push("spirv_coopmat_fill_quad", b(s.spirv_coopmat_fill_quad));
    push(
        "spirv_coopmat_fill_prefetch",
        b(s.spirv_coopmat_fill_prefetch),
    );
    push("spirv_coopmat_stagger", b(s.spirv_coopmat_stagger));
    push(
        "spirv_coopmat_panels_per_stage",
        s.spirv_coopmat_panels_per_stage.to_string(),
    );
    push("spirv_coopmat_stages", s.spirv_coopmat_stages.to_string());
    push("ptx_tensor_f16acc", b(s.ptx_tensor_f16acc));
    push("ptx_tensor_b_lookahead", b(s.ptx_tensor_b_lookahead));
    push("ptx_tensor_bsmem_pad", s.ptx_tensor_bsmem_pad.to_string());
    push(
        "ptx_tensor_ksteps_per_stage",
        s.ptx_tensor_ksteps_per_stage.to_string(),
    );
    push("ptx_tensor_stages", s.ptx_tensor_stages.to_string());
    push("ptx_tensor_nofill", s.ptx_tensor_nofill.to_string());
    push(
        "ptx_deferred_skip_pass",
        s.ptx_deferred_skip_pass.to_string(),
    );
    push("ptx_deferred_online", s.ptx_deferred_online.to_string());
    push("ptx_gemm_grid_order", s.ptx_gemm_grid_order.to_string());
    push("ptx_tensor_force_mw", s.ptx_tensor_force_mw.to_string());
    push("ptx_tensor_force_nw", s.ptx_tensor_force_nw.to_string());
    push("ptx_tensor_warp_spec", b(s.ptx_tensor_warp_spec));
    push("ptx_serial_unroll", s.ptx_serial_unroll.to_string());
    push("ptx_warp_slice", b(s.ptx_warp_slice));
    push(
        "ptx_warp_slice_min_span",
        s.ptx_warp_slice_min_span.to_string(),
    );
    push("ptx_warp_slice_warps", s.ptx_warp_slice_warps.to_string());
    push("ptx_deferred_region", b(s.ptx_deferred_region));
    push("ptx_deferred_split", s.ptx_deferred_split.to_string());
    push("ptx_plan_lowering", s.ptx_plan_lowering.to_string());
    push("spirv_plan_lowering", s.spirv_plan_lowering.to_string());
    push("ptx_emit_cubin", b(s.ptx_emit_cubin));
    rows.iter()
        .map(|(k, v)| format!("{k}: {v};"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// 2026-09-30 (D30): parse a `warn:` policy row's value.
fn parse_irr_policy(key: &str, raw: &str) -> Result<IrrPolicy, String> {
    match raw {
        "allow" => Ok(IrrPolicy::Allow),
        "warn" | "irr" => Ok(IrrPolicy::Warn),
        "deny" => Ok(IrrPolicy::Deny),
        other => Err(format!(
            "### module-config block: '{key}: {other};' — the policy is `allow`, `warn` (or `irr`), or `deny`. Fix: `warn: allow;` to permit `irr` silently (the default), `warn: warn;` to announce each use, `warn: deny;` to refuse `irr` outright."
        )),
    }
}

/// 2026-09-30 (D30): the pure core of the `###` module-config application.
/// Parses the block text with the config grammar, refuses unknown keys, and
/// patches `base` with block > base precedence (per key; the base rows minus
/// the block's keys are re-parsed ahead of the block rows). Tests use this
/// directly — the global store stays CLI/compile-owned.
pub fn apply_module_config_to(
    base: &IrLoweringSettings,
    source: &str,
) -> Result<ModuleConfigApplied, String> {
    let db = crate::dbriev::config_db::ConfigDb::from_str(source)
        .map_err(|e| format!("### module-config block: {e}"))?;
    let block_keys = db.keys();
    let mut applied = Vec::new();
    let mut irr_policy = IrrPolicy::Allow;
    for key in &block_keys {
        if key == "warn" {
            let raw = db.field_string(key, 0).unwrap_or("");
            irr_policy = parse_irr_policy(key, raw)?;
            applied.push(format!("{key}={raw}"));
            continue;
        }
        if !IR_LOWERING_KEYS.iter().any(|(k, _)| k == key) {
            return Err(format!(
                "### module-config block: unknown key '{key}'. Fix: name an ir-lowering key (the rows of config/ir-lowering.dbvl) or the `warn` policy; unknown overrides are refused so a mistuned tier is never silent."
            ));
        }
        let value = match db.field(key, 0) {
            Some(crate::dbriev::v2::DataValue::Int(n)) => n.to_string(),
            Some(crate::dbriev::v2::DataValue::Float(f)) => f.to_string(),
            Some(crate::dbriev::v2::DataValue::String(s)) => s.to_string(),
            // Bool/List/Map rows aren't ir-lowering scalars; the block
            // validation already refused non-keys, so render them bare.
            Some(other) => format!("{other:?}"),
            None => String::new(),
        };
        applied.push(format!("{key}={value}"));
    }
    // Block > base, per key: the base rows minus the block's keys re-parse
    // ahead of the block text; ConfigDb's last-wins index hands the block
    // rows to parse_ir_lowering.
    let text = format!("{}\n{}", render_ir_lowering(base, &block_keys), source);
    let settings = parse_ir_lowering(&text);
    Ok(ModuleConfigApplied {
        settings,
        keys: applied,
        irr_policy,
    })
}

/// 2026-09-30 (D30): apply the module's `###` block to the global settings.
/// Called after the `--config-dir` install so the block wins (D30
/// precedence); returns the applied overrides + the module's `irr` policy.
pub fn apply_module_config(source: &str) -> Result<ModuleConfigApplied, String> {
    let applied = apply_module_config_to(ir_lowering(), source)?;
    if MODULE_IR_LOWERING.get().is_some() {
        MODULE_IR_LOWERING.set(Some(Box::leak(Box::new(applied.settings))));
    } else {
        install_ir_lowering(applied.settings);
    }
    Ok(applied)
}

/// Load `ir-lowering.dbvl` from `dir`, overriding the baked-in config.
/// Missing directory or parse failure is a hard error — a silently ignored
/// override would compile with the wrong tier (e.g. f32-acc instead of the
/// opted-in f16acc tensor tier) and poison every measurement downstream.
pub fn set_ir_lowering_from_dir(dir: &std::path::Path) -> Result<(), String> {
    let path = crate::dbriev::config_db::resolve_config_file(dir, "ir-lowering")
        .ok_or_else(|| format!("no ir-lowering config found in '{}'", dir.display()))?;
    let content = std::fs::read_to_string(&path)
        .map_err(|e| format!("cannot read '{}': {}", path.display(), e))?;
    let settings = parse_ir_lowering(&content);
    install_ir_lowering(settings);
    Ok(())
}

/// Resolve tuning settings for a target triple by longest-prefix match.
///
/// 2026-07-31: Matches `ctx.target_triple` against the `[target.<prefix>]`
/// keys. Falls back to the x86_64 defaults; `warn_unknown_target` reports the
/// fallback so unknown targets never silently inherit x86 assumptions.
pub fn target_settings_for(triple: &str) -> TargetSettings {
    let mut best: Option<(usize, &TargetSettings)> = None;
    for (prefix, settings) in TARGET_SETTINGS.iter() {
        if triple.starts_with(prefix.as_str()) && best.map_or(true, |(blen, _)| prefix.len() > blen)
        {
            best = Some((prefix.len(), settings));
        }
    }
    best.map(|(_, s)| s.clone())
        .unwrap_or_else(|| DEFAULT_TARGET_SETTINGS.clone())
}

/// Is the triple's prefix known to config/targets.dbvl?
pub fn known_target_triple(triple: &str) -> bool {
    TARGET_SETTINGS
        .keys()
        .any(|p| triple.starts_with(p.as_str()))
}

/// Walk config/targets.dbvl's `target.<prefix>` rows.
///
/// 2026-08-03 (Phase 3, data-briev-config plan): migrated from the
/// `[target.<prefix>]` tables in targets.dbvl. Row shape:
/// `target.<prefix>: <float_registers>; <dense_compute_density>; <vector_min_width>;`.
fn load_target_settings() -> HashMap<String, TargetSettings> {
    let content = include_str!("../config/targets.dbvl");
    let db = match crate::dbriev::config_db::ConfigDb::from_str(content) {
        Ok(db) => db,
        Err(e) => panic!("config/targets.dbvl parse error: {}", e),
    };
    let mut out = HashMap::new();
    for key in db.keys() {
        let Some(prefix) = key.strip_prefix("target.") else {
            continue;
        };
        let float_registers = db
            .field_int(&key, 0)
            .map(|v| v as usize)
            .unwrap_or(DEFAULT_TARGET_SETTINGS.float_registers);
        let dense_compute_density = db
            .field_float(&key, 1)
            .unwrap_or(DEFAULT_TARGET_SETTINGS.dense_compute_density);
        let vector_min_width = db
            .field_int(&key, 2)
            .map(|v| v as usize)
            .unwrap_or(DEFAULT_TARGET_SETTINGS.vector_min_width);
        // 2026-09-14 (machine-entry plan): field 3 — the target's ISR
        // mechanism row (inference source for `node @ vector`).
        let isr_mechanism = db.field_string(&key, 3).map(|v| v.to_string());
        // 2026-10-16 (absolute-limit addendum part 1): field 4 — the
        // per-function frame ceiling in bytes. Absent = no declared ceiling.
        let frame_limit_bytes = db.field_int(&key, 4).map(|v| v as u64);
        // 2026-10-21 (target-pressure effect shape): field 5 — FP registers
        // reserved for the accumulator, expression temporaries, and effect
        // arguments. The capability gate is float_registers - fp_reserved_temps.
        let fp_reserved_temps = db
            .field_int(&key, 5)
            .map(|v| v as usize)
            .unwrap_or(DEFAULT_TARGET_SETTINGS.fp_reserved_temps);
        // 2026-10-21 (effect-carry selection): field 6 — minimum temp-mediated
        // Float field count for the carry shape.
        let effect_carry_temp_min = db
            .field_int(&key, 6)
            .map(|v| v as usize)
            .unwrap_or(DEFAULT_TARGET_SETTINGS.effect_carry_temp_min);
        // 2026-10-21 (nested enum layout): field 7 — max inline enum depth.
        let max_enum_inline_depth = db
            .field_int(&key, 7)
            .map(|v| v as usize)
            .unwrap_or(DEFAULT_TARGET_SETTINGS.max_enum_inline_depth);
        // 2026-11-18 (W1-B): field 8 — the `-march` CPU target for the link
        // step. A deployment-target property: the ISA a binary runs on is
        // declared per-target, not inherited from the build host. Absent =
        // no declared march (the link step uses a conservative default).
        let march = db.field_string(&key, 8).map(|v| v.to_string());
        out.insert(
            prefix.to_string(),
            TargetSettings {
                float_registers,
                dense_compute_density,
                vector_min_width,
                isr_mechanism,
                frame_limit_bytes,
                fp_reserved_temps,
                effect_carry_temp_min,
                max_enum_inline_depth,
                march,
            },
        );
    }
    out
}

/// Parse config/ir-lowering.dbvl with per-key defaults.
///
/// 2026-08-03 (Phase 3, data-briev-config plan): migrated from ir-lowering.toml
/// to the flat .dbvl line-table form; still compile-time baked via include_str!.
/// Absent keys fall back to the hardcoded defaults, matching pre-migration.
fn load_ir_lowering() -> IrLoweringSettings {
    parse_ir_lowering(include_str!("../config/ir-lowering.dbvl"))
}

fn parse_ir_lowering(content: &str) -> IrLoweringSettings {
    let db = match crate::dbriev::config_db::ConfigDb::from_str(content) {
        Ok(db) => db,
        Err(e) => panic!("ir-lowering config parse error: {}", e),
    };
    IrLoweringSettings {
        arena_min_budget: db
            .field_int("arena_min_budget", 0)
            .unwrap_or(DEFAULT_IR_LOWERING.arena_min_budget as i64)
            as u32,
        firmem_min_depth: db
            .field_int("circt.firmem_min_depth", 0)
            .map(|v| v as usize)
            .unwrap_or(DEFAULT_IR_LOWERING.firmem_min_depth),
        firmem_max_ports: db
            .field_int("circt.firmem_max_ports", 0)
            .map(|v| v as usize)
            .unwrap_or(DEFAULT_IR_LOWERING.firmem_max_ports),
        clock_hz: db
            .field_int("circt.clock_hz", 0)
            .map(|v| v as u64)
            .unwrap_or(DEFAULT_IR_LOWERING.clock_hz),
        arena_initial_size: db
            .field_int("arena_initial_size", 0)
            .unwrap_or(DEFAULT_IR_LOWERING.arena_initial_size as i64)
            as u64,
        stack_threshold: db
            .field_int("stack_threshold", 0)
            .unwrap_or(DEFAULT_IR_LOWERING.stack_threshold as i64) as u64,
        max_fields_per_alloca: db
            .field_int("max_fields_per_alloca", 0)
            .unwrap_or(DEFAULT_IR_LOWERING.max_fields_per_alloca as i64)
            as usize,
        sso_max_bytes: db
            .field_int("sso_max_bytes", 0)
            .unwrap_or(DEFAULT_IR_LOWERING.sso_max_bytes as i64) as usize,
        callable_inline_weight_threshold: db
            .field_int("callable_inline_weight_threshold", 0)
            .unwrap_or(DEFAULT_IR_LOWERING.callable_inline_weight_threshold as i64)
            as u32,
        aggregate_zero_init_memset_bytes: db
            .field_int("aggregate_zero_init_memset_bytes", 0)
            .map(|v| v as usize)
            .unwrap_or(DEFAULT_IR_LOWERING.aggregate_zero_init_memset_bytes),
        node_inline_weight_threshold: db
            .field_int("node_inline_weight_threshold", 0)
            .unwrap_or(DEFAULT_IR_LOWERING.node_inline_weight_threshold as i64)
            as u32,
        accel_probe_k: db
            .field_int("accel_probe_k", 0)
            .map(|v| v.max(1) as u64)
            .unwrap_or(DEFAULT_IR_LOWERING.accel_probe_k),
        accel_probe_tolerance: db
            .field_float("accel_probe_tolerance", 0)
            .unwrap_or(DEFAULT_IR_LOWERING.accel_probe_tolerance),
        accel_probe_margin: db
            .field_float("accel_probe_margin", 0)
            .unwrap_or(DEFAULT_IR_LOWERING.accel_probe_margin),
        spirv_unroll: db
            .field_int("spirv_unroll", 0)
            .map(|v| v.max(0) as u32)
            .unwrap_or(DEFAULT_IR_LOWERING.spirv_unroll),
        gpu_schedule_buffer_reuse: db
            .field_int("gpu_schedule_buffer_reuse", 0)
            .map(|v| v != 0)
            .unwrap_or(DEFAULT_IR_LOWERING.gpu_schedule_buffer_reuse),
        spirv_row_cooperative: db
            .field_int("spirv_row_cooperative", 0)
            .map(|v| v != 0)
            .unwrap_or(DEFAULT_IR_LOWERING.spirv_row_cooperative),
        spirv_coopmat: db
            .field_int("spirv_coopmat", 0)
            .map(|v| v != 0)
            .unwrap_or(DEFAULT_IR_LOWERING.spirv_coopmat),
        // NB: field_int's second arg is the FIELD INDEX (0 for scalars),
        // not a default — the default comes from DEFAULT_IR_LOWERING via
        // unwrap_or. (Passing 8 here silently read index 8 = None = the
        // R=8 default on every build, pinning the A/B to one config.)
        spirv_coopmat_tile_rows: db
            .field_int("spirv_coopmat_tile_rows", 0)
            .map(|v| v.max(1) as u32)
            .unwrap_or(DEFAULT_IR_LOWERING.spirv_coopmat_tile_rows),
        spirv_image_storage: db
            .field_int("spirv_image_storage", 0)
            .map(|v| v != 0)
            .unwrap_or(DEFAULT_IR_LOWERING.spirv_image_storage),
        spirv_coopmat_f16acc: db
            .field_int("spirv_coopmat_f16acc", 0)
            .map(|v| v != 0)
            .unwrap_or(DEFAULT_IR_LOWERING.spirv_coopmat_f16acc),
        spirv_coopmat_subgroups: db
            .field_int("spirv_coopmat_subgroups", 0)
            .map(|v| v.max(1).min(4) as u32)
            .unwrap_or(DEFAULT_IR_LOWERING.spirv_coopmat_subgroups),
        spirv_coopmat_smem: db
            .field_int("spirv_coopmat_smem", 0)
            .map(|v| v != 0)
            .unwrap_or(DEFAULT_IR_LOWERING.spirv_coopmat_smem),
        spirv_coopmat_fill_pairs: db
            .field_int("spirv_coopmat_fill_pairs", 0)
            .map(|v| v != 0)
            .unwrap_or(DEFAULT_IR_LOWERING.spirv_coopmat_fill_pairs),
        spirv_coopmat_fill_quad: db
            .field_int("spirv_coopmat_fill_quad", 0)
            .map(|v| v != 0)
            .unwrap_or(DEFAULT_IR_LOWERING.spirv_coopmat_fill_quad),
        spirv_coopmat_fill_prefetch: db
            .field_int("spirv_coopmat_fill_prefetch", 0)
            .map(|v| v != 0)
            .unwrap_or(DEFAULT_IR_LOWERING.spirv_coopmat_fill_prefetch),
        spirv_coopmat_stagger: db
            .field_int("spirv_coopmat_stagger", 0)
            .map(|v| v != 0)
            .unwrap_or(DEFAULT_IR_LOWERING.spirv_coopmat_stagger),
        spirv_coopmat_panels_per_stage: db
            .field_int("spirv_coopmat_panels_per_stage", 0)
            .map(|v| v.max(1).min(4) as u32)
            .unwrap_or(DEFAULT_IR_LOWERING.spirv_coopmat_panels_per_stage),
        ptx_tensor_f16acc: db
            .field_int("ptx_tensor_f16acc", 0)
            .map(|v| v != 0)
            .unwrap_or(DEFAULT_IR_LOWERING.ptx_tensor_f16acc),
        ptx_tensor_b_lookahead: db
            .field_int("ptx_tensor_b_lookahead", 0)
            .map(|v| v != 0)
            .unwrap_or(DEFAULT_IR_LOWERING.ptx_tensor_b_lookahead),
        ptx_tensor_bsmem_pad: db
            .field_int("ptx_tensor_bsmem_pad", 0)
            .map(|v| v.max(0).min(992) as u32)
            .unwrap_or(DEFAULT_IR_LOWERING.ptx_tensor_bsmem_pad),
        ptx_tensor_ksteps_per_stage: db
            .field_int("ptx_tensor_ksteps_per_stage", 0)
            .map(|v| v.clamp(1, 2) as u32)
            .unwrap_or(DEFAULT_IR_LOWERING.ptx_tensor_ksteps_per_stage),
        ptx_tensor_stages: db
            .field_int("ptx_tensor_stages", 0)
            .map(|v| v.max(0).min(3) as u32)
            .unwrap_or(DEFAULT_IR_LOWERING.ptx_tensor_stages),
        ptx_tensor_nofill: db
            .field_int("ptx_tensor_nofill", 0)
            .map(|v| v.max(0).min(4) as u32)
            .unwrap_or(DEFAULT_IR_LOWERING.ptx_tensor_nofill),
        ptx_deferred_skip_pass: db
            .field_int("ptx_deferred_skip_pass", 0)
            .map(|v| v.max(0).min(2) as u32)
            .unwrap_or(DEFAULT_IR_LOWERING.ptx_deferred_skip_pass),
        ptx_deferred_online: db
            .field_int("ptx_deferred_online", 0)
            .map(|v| v.max(0).min(1) as u32)
            .unwrap_or(DEFAULT_IR_LOWERING.ptx_deferred_online),
        ptx_gemm_grid_order: db
            .field_int("ptx_gemm_grid_order", 0)
            .map(|v| v.max(0).min(1) as u32)
            .unwrap_or(DEFAULT_IR_LOWERING.ptx_gemm_grid_order),
        ptx_tensor_force_mw: db
            .field_int("ptx_tensor_force_mw", 0)
            .map(|v| v.max(0).min(16) as u32)
            .unwrap_or(DEFAULT_IR_LOWERING.ptx_tensor_force_mw),
        ptx_tensor_force_nw: db
            .field_int("ptx_tensor_force_nw", 0)
            .map(|v| v.max(0).min(16) as u32)
            .unwrap_or(DEFAULT_IR_LOWERING.ptx_tensor_force_nw),
        ptx_tensor_warp_spec: db
            .field_int("ptx_tensor_warp_spec", 0)
            .map(|v| v != 0)
            .unwrap_or(DEFAULT_IR_LOWERING.ptx_tensor_warp_spec),
        ptx_serial_unroll: db
            .field_int("ptx_serial_unroll", 0)
            .map(|v| v.max(0).min(16) as u32)
            .unwrap_or(DEFAULT_IR_LOWERING.ptx_serial_unroll),
        ptx_warp_slice: db
            .field_int("ptx_warp_slice", 0)
            .map(|v| v != 0)
            .unwrap_or(DEFAULT_IR_LOWERING.ptx_warp_slice),
        ptx_warp_slice_min_span: db
            .field_int("ptx_warp_slice_min_span", 0)
            .map(|v| v.max(0).min(65536) as u32)
            .unwrap_or(DEFAULT_IR_LOWERING.ptx_warp_slice_min_span),
        ptx_warp_slice_warps: db
            .field_int("ptx_warp_slice_warps", 0)
            .map(|v| v.max(1).min(8) as u32)
            .unwrap_or(DEFAULT_IR_LOWERING.ptx_warp_slice_warps),
        ptx_deferred_region: db
            .field_int("ptx_deferred_region", 0)
            .map(|v| v != 0)
            .unwrap_or(DEFAULT_IR_LOWERING.ptx_deferred_region),
        ptx_deferred_split: db
            .field_int("ptx_deferred_split", 0)
            .map(|v| v.max(0).min(1) as u32)
            .unwrap_or(DEFAULT_IR_LOWERING.ptx_deferred_split),
        ptx_plan_lowering: db
            .field_int("ptx_plan_lowering", 0)
            .map(|v| v.max(0).min(1) as u32)
            .unwrap_or(DEFAULT_IR_LOWERING.ptx_plan_lowering),
        spirv_plan_lowering: db
            .field_int("spirv_plan_lowering", 0)
            .map(|v| v.max(0).min(1) as u32)
            .unwrap_or(DEFAULT_IR_LOWERING.spirv_plan_lowering),
        ptx_emit_cubin: db
            .field_int("ptx_emit_cubin", 0)
            .map(|v| v != 0)
            .unwrap_or(DEFAULT_IR_LOWERING.ptx_emit_cubin),
        spirv_coopmat_stages: db
            .field_int("spirv_coopmat_stages", 0)
            .map(|v| v.max(1).min(2) as u32)
            .unwrap_or(DEFAULT_IR_LOWERING.spirv_coopmat_stages),
    }
}

/// Load axiom settings from config/axioms.dbv (structured Data Briev —
/// human-editable config, house rule 2026-08-27). Parsed with the full v2
/// parser (quoted mode), same pattern as backend/metadata.rs.
/// Absent fields fall back to the hardcoded defaults (allow, no lemma
/// properties). Panics on parse failure — the .dbv is a compile-time invariant.
fn load_axioms() -> AxiomSettings {
    let content = include_str!("../config/axioms.dbv");
    let doc = crate::dbriev::v2::parse_document_quoted(content)
        .expect("config/axioms.dbv: parse failed — check .dbv syntax");
    let mut settings = AxiomSettings {
        policy: DEFAULT_AXIOM_SETTINGS.policy,
    };
    for group in &doc.data_groups {
        if group.schema_name.as_deref() != Some("AxiomSettings") {
            continue;
        }
        for entry in &group.entries {
            let key = match entry.key {
                Some(ref k) => k.to_ascii_lowercase(),
                None => continue,
            };
            match key.as_str() {
                "policy" => {
                    if let Some(crate::dbriev::v2::DataField::Positional(
                        crate::dbriev::v2::DataValue::String(s),
                    )) = entry.fields.first()
                    {
                        settings.policy = AxiomPolicy::from_str_loose(s);
                    }
                }
                _ => {}
            }
        }
    }
    settings
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Pre-migration config/ir-lowering.toml, frozen as the golden reference
    /// for parity_ir_lowering_dbvl_matches_toml. 2026-08-03: the .toml file is
    /// deleted; edits to config/ir-lowering.dbvl must keep this test green.
    const IR_LOWERING_TOML_GOLDEN: &str = r#"
arena_min_budget = 128
arena_initial_size = 65536
stack_threshold = 4096
max_fields_per_alloca = 15
sso_max_bytes = 6
svo_max_elements = 3
callable_inline_weight_threshold = 40
accel_probe_k = 2
accel_probe_tolerance = 0.0001
accel_probe_margin = 0.05
"#;

    /// Pre-migration config/targets.toml, frozen as the golden reference for
    /// parity_target_settings_dbvl_matches_toml (the `[target.<prefix>]`
    /// tables only). 2026-08-03: the .toml file is deleted; edits to the
    /// `target.*` rows in config/targets.dbvl must keep this test green.
    const TARGET_SETTINGS_TOML_GOLDEN: &str = r#"
[target.x86_64]
float_registers = 16
dense_compute_density = 4.0
vector_min_width = 4

[target.aarch64]
float_registers = 32
dense_compute_density = 4.0
vector_min_width = 4

[target.arm64]
float_registers = 32
dense_compute_density = 4.0
vector_min_width = 4

[target.wasm32]
float_registers = 4294967295
dense_compute_density = 4.0
vector_min_width = 4

[target.wasm64]
float_registers = 4294967295
dense_compute_density = 4.0
vector_min_width = 4

[target.spirv64]
float_registers = 32
dense_compute_density = 4.0
vector_min_width = 4

[target.riscv64]
float_registers = 32
dense_compute_density = 4.0
vector_min_width = 0
# 2026-09-14 (machine-entry plan): riscv64 joins the golden with the
# machine-entry era's isr_mechanism field (no TOML heritage — the parity
# check covers the three legacy tuning fields only).

[target.thumbv7m]
float_registers = 32
dense_compute_density = 4.0
vector_min_width = 0
# 2026-09-14 (rv64-finish plan Phase 5): ARM Cortex-M joins the golden the
# same way — isr_mechanism arm_cortex_m, no TOML heritage.
"#;

    #[test]
    fn module_config_render_parse_roundtrip() {
        // 2026-09-30 (D30): render_ir_lowering is the inverse image of
        // parse_ir_lowering — every known key round-trips its value, so the
        // IR_LOWERING_KEYS table and the parser cannot drift apart silently.
        let s = load_ir_lowering();
        assert_eq!(parse_ir_lowering(&render_ir_lowering(&s, &[])), s);
    }

    #[test]
    fn module_config_keys_are_live_not_inert() {
        // 2026-09-30 (D30): every key in IR_LOWERING_KEYS, applied ALONE,
        // must reach its settings field — a table row the parser ignores
        // would make the block's override silently inert (the D30 sin).
        // Per-key, because a whole-struct comparison can mask one dead row
        // behind the other 44 moving fields.
        let base = load_ir_lowering();
        for (key, is_float) in IR_LOWERING_KEYS {
            let blocks: Vec<String> = if *is_float {
                vec![format!(
                    "{key}: {};\n",
                    base.accel_probe_tolerance * 2.0 + 0.25
                )]
            } else {
                let current = base_int_field(&base, key);
                let bumped = (current + 1).to_string();
                let flipped = if current == 0 {
                    "1".to_string()
                } else {
                    "0".to_string()
                };
                // Each sentinel applies ALONE (rows in one block would be
                // last-wins); the key is live if EITHER changes the settings.
                vec![
                    format!("{key}: {bumped};\n"),
                    format!("{key}: {flipped};\n"),
                ]
            };
            let changed = blocks.iter().any(|block| {
                let applied = apply_module_config_to(&base, block)
                    .unwrap_or_else(|e| panic!("key {key} refused: {e}"));
                applied.settings != base
            });
            assert!(
                changed,
                "key {key} is inert: a block restating it changed nothing"
            );
        }
    }

    /// The integer/bool current value of `key` via a re-render — the same
    /// table render_ir_lowering uses, so this test cannot drift from it.
    fn base_int_field(base: &IrLoweringSettings, key: &str) -> i64 {
        let row = render_ir_lowering(base, &[])
            .lines()
            .find(|l| l.starts_with(key))
            .unwrap_or_else(|| panic!("key {key} missing from render"))
            .to_string();
        let value = row
            .split(':')
            .nth(1)
            .and_then(|v| v.trim_end_matches(';').trim().parse::<i64>().ok());
        value.unwrap_or_else(|| panic!("key {key} renders a non-int value"))
    }

    #[test]
    fn module_config_block_overrides_base() {
        // 2026-09-30 (D30): block > base, per key; untouched keys keep the
        // base (dir/built-in) values.
        let base = load_ir_lowering();
        let applied =
            apply_module_config_to(&base, "ptx_tensor_stages: 2;\naccel_probe_margin: 0.5;\n")
                .expect("valid block");
        assert_eq!(applied.settings.ptx_tensor_stages, 2);
        assert!((applied.settings.accel_probe_margin - 0.5).abs() < 1e-12);
        assert_eq!(applied.settings.arena_min_budget, base.arena_min_budget);
        assert_eq!(
            applied.keys,
            vec![
                "accel_probe_margin=0.5".to_string(),
                "ptx_tensor_stages=2".to_string()
            ]
        );
    }

    #[test]
    fn module_config_unknown_key_refused() {
        let base = load_ir_lowering();
        let err = apply_module_config_to(&base, "ptx_tensor_stagez: 2;\n").unwrap_err();
        assert!(err.contains("unknown key 'ptx_tensor_stagez'"), "{err}");
    }

    #[test]
    fn module_config_warn_policy_rows() {
        let base = load_ir_lowering();
        for (raw, want) in [
            ("allow", IrrPolicy::Allow),
            ("warn", IrrPolicy::Warn),
            ("irr", IrrPolicy::Warn),
            ("deny", IrrPolicy::Deny),
        ] {
            let applied = apply_module_config_to(&base, &format!("warn: {raw};\n"))
                .unwrap_or_else(|e| panic!("warn: {raw}; rejected: {e}"));
            assert_eq!(applied.irr_policy, want, "warn: {raw};");
        }
        let err = apply_module_config_to(&base, "warn: sometimes;\n").unwrap_err();
        assert!(err.contains("`allow`, `warn`"), "{err}");
    }

    #[test]
    fn test_ir_lowering_defaults_match_hardcoded() {
        let s = ir_lowering();
        assert_eq!(s.arena_min_budget, 128);
        assert_eq!(s.arena_initial_size, 65536);
        assert_eq!(s.stack_threshold, 4096);
        assert_eq!(s.max_fields_per_alloca, 15);
        assert_eq!(s.sso_max_bytes, 6);
        assert_eq!(s.callable_inline_weight_threshold, 40);
    }

    #[test]
    fn parity_ir_lowering_dbvl_matches_toml() {
        // Phase 3 migration gate: config/ir-lowering.dbvl must produce exactly
        // the values the TOML it replaces produced. 2026-08-03: the .toml is
        // deleted; this is now a GOLDEN test — the pre-migration TOML is baked
        // below and re-parsed.
        let s = ir_lowering();
        let raw: toml::Value = toml::from_str(IR_LOWERING_TOML_GOLDEN).unwrap();
        let i64_of = |k: &str| raw.get(k).and_then(toml::Value::as_integer).unwrap();
        assert_eq!(s.arena_min_budget as i64, i64_of("arena_min_budget"));
        assert_eq!(s.arena_initial_size as i64, i64_of("arena_initial_size"));
        assert_eq!(s.stack_threshold as i64, i64_of("stack_threshold"));
        assert_eq!(
            s.max_fields_per_alloca as i64,
            i64_of("max_fields_per_alloca")
        );
        assert_eq!(s.sso_max_bytes as i64, i64_of("sso_max_bytes"));
        assert_eq!(
            s.callable_inline_weight_threshold as i64,
            i64_of("callable_inline_weight_threshold")
        );
    }

    #[test]
    fn test_ir_lowering_warp_slice_tunables_parse_and_clamp() {
        // 2026-09-30 (stage-5 5c): the warp-slice pair — defaults
        // reproduce the historical hardcoded 512 / 4 (shipped config
        // asserted), absent fields fall back, explicit values parse,
        // clamps bound the geometry knobs.
        let d = parse_ir_lowering("");
        assert_eq!(d.ptx_warp_slice_min_span, 512, "absent → default");
        assert_eq!(d.ptx_warp_slice_warps, 4, "absent → default");
        let shipped = ir_lowering();
        assert_eq!(shipped.ptx_warp_slice_min_span, 512, "shipped config");
        assert_eq!(shipped.ptx_warp_slice_warps, 4, "shipped config");
        let e = parse_ir_lowering("ptx_warp_slice_min_span: 64;\nptx_warp_slice_warps: 8;\n");
        assert_eq!(e.ptx_warp_slice_min_span, 64);
        assert_eq!(e.ptx_warp_slice_warps, 8);
        let lo = parse_ir_lowering("ptx_warp_slice_min_span: -5;\nptx_warp_slice_warps: 0;\n");
        assert_eq!(lo.ptx_warp_slice_min_span, 0, "clamped low");
        assert_eq!(
            lo.ptx_warp_slice_warps, 1,
            "zero warps → 1 (no modulo panic)"
        );
        let hi = parse_ir_lowering("ptx_warp_slice_warps: 99;\n");
        assert_eq!(hi.ptx_warp_slice_warps, 8, "clamped high (block ≤ 256)");
    }

    #[test]
    fn test_target_settings_x86_64() {
        let s = target_settings_for("x86_64-unknown-linux-gnu");
        assert_eq!(s.float_registers, 16);
        assert_eq!(s.fp_reserved_temps, 4);
        assert_eq!(s.effect_carry_temp_min, 3);
        assert_eq!(s.max_enum_inline_depth, 2);
        assert_eq!(s.dense_compute_density, 4.0);
        assert_eq!(s.vector_min_width, 4);
        assert!(known_target_triple("x86_64-unknown-linux-gnu"));
    }

    #[test]
    fn parity_target_settings_dbvl_matches_toml() {
        // Phase 3 migration gate (targets): config/targets.dbvl's `target.*`
        // rows must produce exactly the per-prefix tuning the targets.toml
        // `[target.<prefix>]` tables produced. 2026-08-03: the .toml is
        // deleted; this is now a GOLDEN test — the pre-migration TOML tables
        // are baked below and re-parsed.
        let db_map = load_target_settings();
        let raw: toml::Value = toml::from_str(TARGET_SETTINGS_TOML_GOLDEN).unwrap();
        let toml_targets = raw.get("target").and_then(toml::Value::as_table).unwrap();

        assert_eq!(
            db_map.len(),
            toml_targets.len(),
            "target-prefix count diverges between .dbvl and .toml"
        );
        for (prefix, value) in toml_targets {
            let t = value.as_table().unwrap();
            let settings = db_map
                .get(prefix)
                .unwrap_or_else(|| panic!("prefix '{}' missing from targets.dbvl", prefix));
            assert_eq!(
                settings.float_registers as i64,
                t.get("float_registers")
                    .and_then(toml::Value::as_integer)
                    .unwrap(),
                "float_registers for '{}' diverges",
                prefix
            );
            assert_eq!(
                settings.dense_compute_density,
                t.get("dense_compute_density")
                    .and_then(toml::Value::as_float)
                    .unwrap(),
                "dense_compute_density for '{}' diverges",
                prefix
            );
            assert_eq!(
                settings.vector_min_width as i64,
                t.get("vector_min_width")
                    .and_then(toml::Value::as_integer)
                    .unwrap(),
                "vector_min_width for '{}' diverges",
                prefix
            );
        }
    }

    #[test]
    fn test_target_settings_aarch64() {
        let s = target_settings_for("aarch64-unknown-linux-gnu");
        assert_eq!(s.float_registers, 32);
    }

    #[test]
    fn test_target_settings_wasm_unlimited() {
        let s = target_settings_for("wasm32-unknown-wasi");
        assert_eq!(s.float_registers, 4294967295);
    }

    #[test]
    fn test_unknown_target_falls_back_to_x86() {
        let s = target_settings_for("mips-unknown-linux");
        assert_eq!(s, DEFAULT_TARGET_SETTINGS);
        assert!(!known_target_triple("mips-unknown-linux"));
    }

    #[test]
    fn test_longest_prefix_wins() {
        // A more specific prefix beats a shorter one (both present).
        let s = target_settings_for("x86_64-foo");
        assert_eq!(s.float_registers, 16);
    }

    // ── Axiom settings (plan 2026-08-26-axiom-facility) ──

    #[test]
    fn axioms_dbv_parses() {
        let s = load_axioms();
        // config/axioms.dbv currently ships policy: allow.
        assert_eq!(s.policy, AxiomPolicy::Allow);
    }

    #[test]
    fn axiom_policy_from_str_loose() {
        assert_eq!(AxiomPolicy::from_str_loose("allow"), AxiomPolicy::Allow);
        assert_eq!(AxiomPolicy::from_str_loose("Warn"), AxiomPolicy::Warn);
        assert_eq!(AxiomPolicy::from_str_loose(" deny "), AxiomPolicy::Deny);
        // Unknown values fall back to allow, never deny.
        assert_eq!(AxiomPolicy::from_str_loose("sometimes"), AxiomPolicy::Allow);
        assert_eq!(AxiomPolicy::from_str_loose(""), AxiomPolicy::Allow);
    }
}
