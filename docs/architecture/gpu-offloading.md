# GPU Offloading — `accel` Keyword, Device-Agnostic Runtime

**Date added:** 2026-06-18 · **Rewritten:** 2026-08-06 (accel plan,
Design A)
**Status:** Active — the `accel` keyword + `briev_accel_rt` runtime replace the
removed `#gpu` pragma family.

---

## Model

See [Writing an ABV kernel](writing-abv-kernels.md) for a counted work set
and a striped GEMV with a typed host caller.

The PTX and SPIR-V drivers register types before acceleration analysis, then check device intrinsics from the selected kernel bodies. Calls from kernels still resolve against the full program. A host-only helper does not require device support for its intrinsics. Selecting PTX does not turn a host-only `main` into a kernel.

Run `brievc build kernel.abv --explain=accel` to print the eligibility
verdict and proof reasons for each candidate on standard error. The report
describes the frontend proof. Target capabilities and the native offload
policy still determine whether and how the build emits device code.
The option preserves the build's exit status.

The Vulkan SPIR-V path negotiates `storageBuffer8BitAccess` for 8-bit
state and `shaderInt8` when an image performs 8-bit arithmetic or
comparison. The device driver refuses an image whose declared capabilities
were not negotiated. Pure byte copies therefore stay valid on storage-only
devices; OpenCL's internal byte-pointer ABI already declares `Int8`.

GPU offloading is requested with the **`accel` keyword** on a `node`/`txn`
(`accel node name [i < N][i == N] { ... }`) or the module shortcut
built with `--accel=try-all`. The work-item counter `i` is a REAL state field
(`let i: Int = 0;` + `i = i + 1`); `accel` marks the native counted loop as a
parallel map over work-items. The compiler PROVES the map (disjoint affine
per-`i` writes, counter advance, flat types) and then either coalesces the
loop into one GPU dispatch or runs it natively on CPU.

See `docs/plans/2026-08-06-accel-gpu-offload.md` (design + phases),
`docs/plans/2026-08-06-endprogram-beginprogram.md` (process-boundary
keywords), and SPEC §9.7.

---

## Compilation Flow

```
Briev source
    │
    ├──→ Frontend analysis (src/analysis/accel.rs) →
    │       For each accel candidate:
    │         1. Eligibility proof (bound, disjoint writes, purity, flat types)
    │         2. Cost model (crossover) → AccelDecision { Gpu | Probe | Cpu }
    │         Stored in AnalysisResults.accel (frontend-driven dispatch)
    │
    ├──→ Native CPU binary (LLVM backend) — always emitted:
    │       • the counted loop runs natively (each firing = one work-item)
    │       • Gpu/Probe bodies get a dispatch wrapper @txn_<name> that calls
    │         briev_accel_launch (with device/verdict gate) or @txn_<name>_cpu
    │       • per-node entry flags for beginprogram entry loops
    │
    └──→ SPIR-V kernel emission (src/backend/llvm/kernel.rs) →
            Reuses the LLVM expression/statement emitter against a
            kernel-scoped %State (the buffer/scalar projection); work-item id
            bound to get_global_id; llc --mtriple=spirv64 → blob embedded.
```

---

## `accel` Keyword (Design A — no virtual variables)

```briev
let i: Int = 0;
accel node force [i < nb][i == nb] {
    dv[i] = force_on(i);       // per-work-item compute (disjoint affine write)
    i = i + 1;                 // native counted-loop advance
    term;
};
```

- `i` is a real state counter; every reference is valid runtime state.
- The precondition `[i < N]` is the loop bound and firing gate; the
  postcondition `[i == N]` is the goal ("loop until true").
- **Eligibility proof** (`accel.rs` and `hir/accel.rs`): `i` is a state
  counter incremented in the body; every state-array write must be
  non-aliasing across distinct work-items, checked **jointly across every store
  site** to the same array. The proof resolves immutable body-local `let`
  bindings and uses dominating preconditions/path guards to restrict the
  active work-item domain (for example, `(i & 31) == 0` makes `i >> 5`
  injective). Two individually injective sites such as `y[i]` and `y[i + 1]`
  are not disjoint across work-items and must be rejected. Unsupported or
  mutable local indices stay on the CPU path with a diagnostic naming the
  original source index. Value types are flat (TypeUniverse, never
  name-matching); kernel statements are pure.
- **Guarded lowering**: an admitted `when` is preserved in the device kernel
  rather than dropped or made unconditional. SPIR-V lowers it to structured
  selection (`OpSelectionMerge` + `OpBranchConditional`); the general PTX
  emitter lowers integer-index guard conditions to a predicated skip.
  Unsupported guard forms remain an honest emission error.
- **Dispatch**: the GPU path launches N work-items once and fast-forwards the
  counter to N (the loop exits after one firing); the CPU path runs the
  counted loop natively.
- Policy mode: `--accel=try-all` / `force` / `try-all-force` — see
  SPEC §9.7.

---

## Process Boundary Keywords

- `endprogram [code];` — genuinely exits the process (SPEC §11.5). LLVM emits
  `call @__exit(i64 code)` (briev_rt.c, runs atexit cleanup). Unlike `term`
  (transaction end), a node with an always-true precondition cannot re-fire
  after `endprogram`.
- `beginprogram` — an optional precondition conjunct marking the program
  entry (SPEC §11.5.1). A `[beginprogram && <state>][<goal>]` node is an
  **entry loop**: entered once when its state conditions hold, the body loops
  until the goal. The goal must be provably reachable (compile error
  otherwise); at most one beginprogram node may be eligible at start
  (compile-time conflict proof). A per-node `@briev_begin_<name>` flag gates
  the precondition and is cleared when the goal is met.

---

## Runtime — `briev_accel_rt` (device-agnostic)

`lib/runtime/briev_accel_rt.c` is a **dispatcher over a pluggable
device-driver table**. The compiler never names a device: it emits SPIR-V
blobs + per-kernel layout descriptors + calls a stable `briev_accel_*` ABI.

```c
int  briev_accel_init(const BrievKernelDesc* descs, uint32_t n);
int  briev_accel_launch(uint32_t idx, const void* state, uint64_t work_n);
int  briev_accel_available(void);
int  briev_accel_cuda_lane(void);  // 1 = active lane is CUDA (see below)
int  briev_accel_probe(...);   // auto-tuning probe
```

**Dual-image dispatch (2026-09-30).** A kernel desc can carry TWO
images: the SPIR-V blob (Vulkan/OpenCL) and a PTX/cubin blob (CUDA).
Some image pairs do NOT share one launch grid — the f16 tensor PTX
image decodes its own CTA tile (`ctaid.x`, `mw·32 × nw·64`, dynamic
smem stages) while the SPIR-V image decodes the `(16·R·64)` workgroup
grid. For such kernels the generated runner emits BOTH geometries and
selects at dispatch time with `briev_accel_cuda_lane()` — a read-only
report of `select_driver`'s already-made choice (image-aware chain +
`BRIEV_ACCEL_DEVICE` override; no second selection logic to drift).
The PTX image's grid contract (`block_threads`, `shared_bytes`,
`ptx_tensor`) travels with the blob through the merge in
`src/compile.rs`. Single-image programs never call the query and emit
the same dispatch they always have. (Origin: GEMM 4096³ cubin IMA —
BUGS.md "GEMM 4096³ … FIXED 2026-09-30".)

- `BrievDeviceDriver` function-pointer table; drivers consume SPIR-V:
  `briev_dev_vulkan` (Vulkan compute) + `briev_dev_opencl` (OpenCL 3.0 IL),
  loaded via `dlopen`, selected by `BRIEV_ACCEL_DEVICE` env + fallback chain
  (Vulkan → OpenCL → CPU).
- Generic pack/unpack: the runtime packs the kernel `%State` projection
  (arrays + scalars, kernel field order) into one flat device buffer per
  launch; each driver only uploads, dispatches, downloads.
- **Auto-tuning probe** (`Probe` decisions): runs the CPU and GPU lanes on
  separate state copies, times each over `accel_probe_k` full-map runs, and
  commits GPU only when `GPU×(1+margin) < CPU` AND the outputs match within
  tolerance (the correctness gate). Tunables:
  `config/ir-lowering.dbvl` (`accel_probe_k`/`_tolerance`/`_margin`).

SPIR-V is the portable device format (NVIDIA NVK, AMD RADV, Intel ANV, Apple
MoltenVK, LLVMPipe). A CUDA driver would need a PTX emitter — a compiler
backend, never a glue change.

---

## CLI

- `--backend gpu` routes to the LLVM backend (the accel path is keyword-
  driven; no `--gpu-offload` flag — removed 2026-08-06).

---

## Performance Considerations

1. **Crossover**: the cost model's device constants belong in config
   (measured per device, not guessed) — calibration is a documented follow-up.
2. **Buffer coalescing**: array fields are emitted as one flat projection per
   kernel (SoA layout), so coalesced access falls out of the layout.
3. **Workgroup sizing**: tunable in the drivers; the kernel's global-id is the
   work-item counter.
4. **Probe overhead**: bounded by `accel_probe_k` full-map runs, once per
   reached Probe kernel in a process. Forced kernels skip the probe.

---

## 2026-09-01 — The GPU backend after the breakthrough day

Measured on RTX 3060 (the canonical device for every number below):

### Kernel synthesis tiers (automatic — the shape decides, never a keyword)

| tier | trigger | M1 GEMV | 4096³ GEMM |
|---|---|---|---|
| work-item (flat) | eligible body | 0.89ms | 6717ms |
| cooperative rows + vec4 | bare counter, K%32==0 | 0.245ms | — |
| tiled GEMM (shared mem) | counter decomposed (m=i/N, n=i%N), M/N/K%64 | — | 25.3ms |
| tensor (coopmat, f16) | Float16 fields + device gate | **FAULTED on device** — knob off | — |

ggml-cuda same-GPU anchors: GEMV 0.213ms (we win batched: 0.205ms), GEMM
10.9ms / 12.6 TFLOP/s (our tiled: 42%; the gap IS tensor cores — their
number on a SIMT-peak card is an fp16/tf32 path).

### `brievc run x.abv`

The CLI links and executes the same generated host runner that `build`
emits. The runner evaluates node guards, seeds host state, selects the
device-specific dispatch geometry and downloads observable results. CLI
runs include first and last array elements in the final state report and
propagate link or execution failures. The host link uses `cc` and the GPU
runtime archives staged alongside the source. The runtime loads device
drivers dynamically. Installed compiler packages include the archives
under `lib/runtime`.

Standalone host nodes can assign scalar fields. For host-side array writes,
populate the arrays in a native `.bv` program and pass them through the
accelerator module's typed `gpu.run` interface. The standalone scheduler
does not synchronize host array writes with resident device buffers.

Measure host compilation and device initialization as cold-start costs.
For steady-state measurements, use a linked runner and match the reference's
input update, dispatch, synchronization and readback boundaries.

A native `.bv` import compiles the `.abv` source in its own pipeline.
The runner artifact carries the same checked buffer table used to generate
the C interface. The import resolver uses that table to synthesize the
alias receiver's typed `run` member. The final native link includes the
generated runner and an adapter to its typed C entry point. The adapter
serializes calls because the runner and device runtime own static state.
Each invocation still has a fresh GPU lifecycle and transactional output
publication. The initial native link supports one accelerator module.

The [runner guide](../guides/running-abv.md) gives the shell and native-host
entry points, including the current runtime lifecycle.

Native library mode uses the same scheduler with typed, named bindings.
Each call validates its buffer descriptors, seeds private state, and owns
the device runtime until shutdown. The native launch wrappers check readback
at each dispatch boundary so later projection reuse cannot overwrite a
previously observed array. The wrapper publishes caller outputs only after
the reactor finishes successfully.

### First use in mixed programs (2026-12-22)

The single-threaded wrapper initializes the descriptor registry once.
Both the ready edge and the initialization edge then check the current
kernel's verdict. Only a pending verdict (-1) measures the two lanes.
CPU (0) and GPU (1) are both final. A forced kernel checks availability
directly. A copying probe may overwrite a device buffer using sandbox
inputs, so it clears the resident seeds. The mixed wrapper downloads
writes after each real resident launch, leaving the host ready to seed
the next real launch. This rule depends on that readback contract.

### Resident-launch soundness gate for `.bv` (Track B)

The resident path leaves results in VRAM between launches — the staging
window is stale by design. `analyze_resident_safety` (accel.rs) proves
all-readers-are-kernels per array field: every reader/writer in the
program must be an eligible accel kernel body (host partitions, non-accel
txns, defns, contracts are walked; top-level initializers are the seed
and are excluded). Kernel-pinned programs emit
`briev_accel_launch_resident` + `briev_accel_download_written` (pull only
is_write fields); anything else keeps the exact full-copy path. The gate
is all-or-nothing per program: mixed resident/full-copy is unsound
(full-copy packs the stale staging into VRAM). CPU-fallback coherence:
`briev_accel_invalidate_resident` clears the seed after any CPU body.

Both resident readback entry points scatter descriptor fields marked written.
The generated runner uses the schedule's write set for ordinary kernel nodes.
Authored PTX overrides and fused or split kernels retain conservative staging
until their effects are carried by the emitted images. For known writes, CUDA
requests the union of their projection byte ranges from device memory, then
scatters in descriptor order. It waits for the stream even for an empty write
set. Read-only buffers and host-owned counters stay out of this transfer. A
failed ranged readback leaves host state untouched. Other drivers use their
existing staging path. Image downloads use a separate driver callback.

Derived CUDA kernels admit binary16 and binary32 arrays on the floating
path and signed/unsigned 8-bit arrays on the general elementwise path.
Byte reads use `ld.global.u8`/`ld.global.s8` and widen explicitly to the
float accumulator; byte writes truncate the low eight bits and store with
`st.global.u8`/`st.global.s8`. The typed integer path admits one-dimensional
signed 64-bit arrays in flat nodes with a constant work-item count. Each
access uses the work-item index directly. The operations are literals,
loads, stores, negation and wrapping addition, subtraction and
multiplication. The builder resolves every array representation through
the casting graph and checks the projection extent before emitting PTX.
Unqualified cases produce a diagnostic in a PTX-only build and use the
portable path in a dual-image build.

For an unsplit promoted binary32 reduction whose additive accumulator
update addresses the same cell read by normalization, one warp publishes
the source accumulator. It adds the incoming value to the reduced
contribution, stores the result, then normalizes. The block rejoins after
the write. Split reductions need a separate effect and storage contract
because their intermediate records occupy the accumulator projection.

### The buffer-contract Foreach fix (found BY the gate's negative test)

collect_stmt_buffers had no Foreach arm — cooperative kernels'
read/write_buffers were EMPTY since the cooperative rung landed, making
the eligibility array_is_flat checks vacuous. Fixed; regression tests in
accel.rs (resident_gate_tests).

### The f16 tensor fault (open — vendor-level)

Float16 joins the Float category (`type Float16 : Float, Float`), f16
shapes are on the kernel surface, and the tensor emitter produces
spirv-val-clean kernels — but the device path faults: writes stop at
~8.4MB into y (row 1027 of 4096; y-fill sentinel trace), workgroup ~2^12,
variant- and size-independent (256³ SEGFAULTs). The f32 coopmat kernel
(identical structure) ran 4096³ fully correct — the fault is in the
driver/NVVM f16 fragment path. `spirv_coopmat: 0` (off) until a vendor
tooling investigation (nsight-compute, DXC cross-compile) lands. Full
fingerprint: docs/plans/2026-09-01-m2-tensor-cores.md.

### Terminology

Canonical type spelling is `Bit<N>` (BUGS.md "Bits tripwire"); the
de-hashtag purge (fundamentals + protocols bare, hashword mechanisms
stay) is planned in docs/plans/2026-09-01-float16-float-join-and-purge.md
— Float16 : Float already landed as the first bare fundamental join.

### Prepared native imports

The import receiver provides prepare, execute, typed per-port upload/read,
and close alongside its one-shot run method. A generation-checked session
holds the runtime, compiled pipelines and a single projection for all kernel
nodes. Imported arrays remain addressable until close. Their device lifetimes
extend past their last GPU consumer because a later host read can observe
them. Both device images and the host tables use this same layout.

The generated host scheduler drives both entry points. A prepared execution
derives an ordered stream of scalar copies and dispatch commands from the
same guards, extents and per-kernel field tables used for synchronous
execution. The first execution seeds the projection once; later executions
reuse resident arrays and restart the host scheduler from its initial scalar
state, so counted work is re-armed without uploading an array again. Host
wall time can be measured explicitly with `ClockMonotonicNs#()` around
`execute` without changing the dispatched work. Each scalar command owns the
bytes visible when it was enqueued.
A host observation, a full command buffer, or execution completion drains
pending work. The host receives a result only after the required device work
has completed. Vulkan records a fresh command buffer with transfer and
compute dependencies. CUDA uses one ordered stream and drains it once per
batch, with scalar values in pinned staging slots. Drivers without the
required CUDA context or staging support use the synchronous path.
In a prepared CUDA context, projection uploads use the pinned host mirror
on the launch stream. The port operation waits for that transfer before
returning, so later dispatches see the uploaded bytes and the mirror can
be reused.
The scheduler still derives the commands on every execution. After an
uninterrupted batch repeats, its recording can be reused when all command
operands match. Equality checks the command order and kinds, scalar offsets,
widths and bytes, and the dispatch kernel handles and extents. Stable
bindings come from prepared-session ownership. Input array uploads may
change the device bytes at those bindings. Host observations, capacity
flushes, differing commands, and unavailable recording support use fresh
batches. Close releases the recording before the resources it borrows.

For a flat, fixed-extent derived CUDA batch with no projected scalar
reads, the runner can emit a candidate using scheduler order and the
selected images' effects. The eager A/B path can record it during
prepare without seeding the projection or running guards. Execution
still derives the actual commands. On mismatch or a segment boundary,
the candidate is discarded and the observed-batch path can learn
the real sequence. Capture failure also leaves the observed-batch
path available. Transfers continue to use the prepared port operations.
[Native usage](../guides/running-abv.md#prepare-once-from-native-briev)

The [resident GEMV check](../../scripts/check_resident_gemv.py) uses CUDA and
Nsight Systems to verify one warm-up and 100 reuses at two work sizes.
It checks numerical outputs, the initial projection upload, scalar copies
between launches and the final readback. A run with one fewer launch must
fail the trace verifier. Build a native compiler first, then run
`python3 scripts/check_resident_gemv.py --out /tmp/briev-resident-gemv`,
using a new output directory for each run. The two timing measurements are
diagnostic and depend on GPU clocks, load and profiler overhead.

### Host runner roots (#248)

The accelerator schedule and host runner enumerate bare reactive nodes.
A callable transaction requires a caller to bind its arguments. Importing
one does not schedule its precondition or body as a separate firing.
This distinction applies to both AST and typed HIR schedules.

## Atomic ordering on GPU targets (#276)

The source ordering words are target-independent requests, not tuning knobs.
The GPU backends lower them to what each target actually provides:

- **PTX / NVPTX** has no `.sc` atom modifier. A `seq` request emits the NVPTX
  sequential pattern — `fence.sc.sys` followed by the closest acquire/sys
  atomic — while explicit `relaxed`, `acquire`, `release` and `bartered`
  (`acq_rel`) map directly at GPU scope. CAS uses its success ordering; the
  front end guarantees the failure ordering is never stronger than success.
- **Vulkan / SPIR-V** has no sequentially-consistent atomic or fence. A `seq`
  request maps to Device-scope `AcquireRelease | UniformMemory` atomics plus
  `OpMemoryBarrier(AcquireRelease | UniformMemory)`, the strongest ordering
  Vulkan exposes. Explicit orderings map to their matching masks. On a failed
  compare-exchange Vulkan forbids Release/AcquireRelease, so a `seq` failure
  arm uses the strongest legal read order (`Acquire | UniformMemory`).

These are per-target upper bounds. Do not describe the Vulkan lowering as C++
`seq_cst`: cross-vendor sequential consistency is not available in the Vulkan
memory model. Native LLVM output keeps native `seq_cst` instructions.

### Measuring CUDA host waits

For a prepared CUDA workload that launches kernels and copies data in both
directions, capture a local Nsight Systems trace and inspect the SQLite export.

```sh
nsys profile --trace=cuda --cuda-graph-trace=node --sample=none --cpuctxsw=none --export=sqlite --output profile ./workload
python3 scripts/cuda_waits.py profile.sqlite
python3 scripts/cuda_waits.py --json profile.sqlite
```

The JSON fields `transfer_busy_ms` and `kernel_busy_ms` count the union
of the respective activity intervals across the export. Concurrent streams
count once. `transfer_span_ms` includes the gaps from the first transfer
start to the last transfer end. `kernel_transfer_overlap_ms` counts time
covered by both unions. Only HtoD and DtoH copies contribute. Directional
counts, bytes and summed durations still include each copy. Use a trace
scoped to the workload and device of interest. Cross-device overlap in a
combined export cannot establish concurrency on one GPU.

The report sums host time in `cuStreamSynchronize` separately from device
kernel and copy durations. These intervals can overlap. A wait includes
useful work in flight, so its duration is no estimate of removable overhead.
The reader rejects missing or ambiguous wait sources, absent kernels,
incomplete transfer coverage and invalid durations or byte counts. Validate
the workload output independently before interpreting a trace.

### Rust caller safety (22 December 2026)

The C ABI for `briev_accel_push_ranges`, `briev_accel_push_strided` and
`briev_accel_probe` is unchanged. Direct Rust calls require an unsafe
block. The caller must establish valid descriptor counts and ranges,
nonoverlapping copy regions and synchronized device access. Probe callbacks
must accept independent byte copies of the context and must never retain
temporary pointers. See the [runtime contracts](../../src/accel_rt.rs).

### Native dispatch linking · 31 December 2026

The LLVM emitter reports whether it emitted kernel descriptors. Even
an empty device image can require host dispatch to choose CPU fallback.
When linking such a host, resolve the accelerator and GPU archives from
the installed runtime or checkout, just as for accelerated imports.
A missing archive is a build error before the linker runs. IR-only and
no-link builds need no archives. Ordinary hosts retain optional archive
linkage for foreign calls. See the [package control](../../tests/abv_runner_parity.rs).
