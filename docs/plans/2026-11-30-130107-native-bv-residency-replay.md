---
schema: "codex-work-plan/v1"
created_at: "2026-11-30T13:01:07+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "51e65fa2949e1389658b66dc3ec6742d6e45a0f0"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-11-30-112751-callable-prepared-abv.md", "docs/plans/2026-11-30-101451-vulkan-replay-cuda-graph.md"]
---

# native-bv-residency-replay

## Purpose

Measure one-shot, prepared resident, and recorded execution from native .bv on the same RTX 3060.

## Approach and alternatives

Use the stdlib two-dot prepared example and identical generated images across the three modes. Preserve production one-shot and prepared paths, and connect the same generated import bridge to benchmark-only capture of the fixed dispatch trace. Run matched process rounds and distinguish setup, execution, transfer and completion.

Use the public one-shot and prepared calls as baselines. Measure replay through the same generated Briev host and import bridge using a benchmark-only fixed-trace adapter. A standalone driver loop would exclude the public call and scheduling costs.

## Scope and documentation

The experiment uses generated host LLVM IR, a copy of the generated import bridge, and instrumented copies of both device drivers. The tracked deliverable is this plan and measurement record. The reproduction bundle contains the benchmark source and raw evidence.

## Verification

- Baseline 51e65fa29 with no runtime replay. Verify full results for multiple inputs, deliberate dropped-dispatch failure, identical Vulkan/CUDA physical UUID, exact dispatch counts, and report separate profiling runs and raw artifacts. A consistent nonpositive paired difference refutes a latency gain at the tested shape. No production code change.

## Results and evidence

The device results and reproduction command appear below.

## Change history

- 2026-11-30T13:01:07+01:00 — Plan created before implementation.

- 2026-11-30T13:08:38+01:00 — The initial device checks found two scalar uploads per execution, even with arrays resident. The recorded arm captures those scalar resets along with both dispatches, with arrays kept in the same allocation. CUDA legacy context returned CUDA_ERROR_INVALID_CONTEXT (201) during the captured scalar copy. Use the same v4 context and v2 memory symbols for all three CUDA arms, then run separate unmodified-context controls. The benchmark-only driver adaptors and generated bridge retain the existing .bv lifecycle. Raw evidence is in target/native-bv-replay/raw.


## Device results, 30 November 2026

The native script imports the accelerator from the prepared example. Its first
stdlib `dot!` dispatch reduces 64 independent groups of 32 FP32 values. The
second reduces those partials into two results. The same generated images,
projection, buffers and dispatch geometry are used in all three arms of each
backend. Vulkan and CUDA check the selected RTX 3060 UUID
`c00ac391-7cb7-eac6-47b0-e42fa5dbcbff`. Vulkan uses 32-thread shader workgroups
with flattened dispatch counts 64 and 2. See the [prepared accelerator
source](../../examples/gpu/prepared/reduce.abv).

- **One-shot** calls `gpu.run` per invocation. It creates a device session
  and prepares the images every call, downloads writes after each dispatch,
  delivers both output arrays, and shuts the device session down.
- **Prepared** calls `gpu.prepare` once per process. It uploads inputs once per
  epoch, calls `gpu.execute` repeatedly with both data arrays resident, and
  reads the two-value result once per epoch. The separate partial read is a
  correctness check. Each execution uploads one eight-byte scheduler scalar
  per dispatch and waits for each dispatch.
- **Replay** uses the same prepared API with the benchmark adapter installed.
  The first execute records the fixed sequence of two scalar resets and two
  dispatches. Later executions launch that recording once and wait once.
  Uploads and reads use the same prepared API as above. CUDA Graph nodes were
  checked by type. Vulkan uses a dedicated command buffer so port transfers
  can continue using the runtime's ordinary command buffer.

Each timed process ran two epochs with different input values and weights.
The test checks all 64 partials and both results with an exact independent
formula. It checks every one-shot invocation and the final invocation of
each prepared or replay epoch. Six single-invocation qualification processes
exercise the same geometry with a readback at every execution. Omitting the
first dispatch failed the partial oracle on both drivers. The original
compiler-linked one-shot and prepared binaries also passed correctness
checks on both APIs. Both embedded Vulkan images passed
`spirv-val --target-env vulkan1.3`.

The table reports medians of process p50s and p95s from eight rotated and
reversed rounds. One-shot processes ran 10 calls per epoch and the two
prepared processes ran 256. Each epoch discards the first five one-shot
measurements or first eight prepared measurements from the warm statistics.
The clocks bracket the actual import bridge calls and do not include
validation or printing.

| Backend | One-shot p50 / p95 | Prepared execute p50 / p95 | Replay execute p50 / p95 | Paired prepared / replay p50 |
|---|---:|---:|---:|---:|
| Vulkan | 204.30 / 244.70 ms | 86.58 / 134.51 µs | 15.95 / 17.09 µs | 5.65× |
| CUDA | 159.32 / 182.02 ms | 14.99 / 23.84 µs | 8.56 / 10.63 µs | 1.76× |

Both paired gains were positive in all eight rounds. The replay speedup
ranges were 2.41–7.40× on Vulkan and 1.37–2.39× on CUDA. The one-shot and
prepared columns have different completion boundaries, since one-shot
returns host outputs and the prepared timing is execution only. One-shot
init and shutdown together took about 198 ms on Vulkan and 155 ms on CUDA.
That accounts for over 95% of the one-shot time. The one-shot-to-prepared
difference measures the API lifecycle and transfer policy together. It
cannot isolate the effect of array residency.

### Time within prepared execution

Times are microseconds. Values are independently aggregated medians, so
columns can differ slightly from the total. The host wait interval includes
device work.

| Backend and mode | Scalar uploads on host | Record commands | Submit or launch | Wait | Other host work |
|---|---:|---:|---:|---:|---:|
| Vulkan prepared | 46.95 | 12.29 | 6.81 | 20.71 | 1.21 |
| Vulkan replay | In recording | Once | 3.68 | 11.98 | 0.32 |
| CUDA prepared | 4.64 | — | 3.76 | 6.12 | 0.69 |
| CUDA Graph | In graph | Once | 4.91 | 3.18 | 0.44 |

Setup and teardown remain separate. Prepare plus close took 219–228 ms on
Vulkan and 192–198 ms on CUDA across the two arms. Initial projection
transfer took 775–862 µs on Vulkan and 23–26 µs on CUDA. In the second epoch,
updating data plus weights incurred around 53–69 µs on Vulkan and 12–17 µs
on CUDA. The final result read in that epoch took about 26–53 µs on Vulkan
and 11 µs on CUDA. The larger partial read is excluded from those result
read timings. First execution including seed and recording took 990 µs on
Vulkan and 260 µs on CUDA, of which recording itself took 23 and 78 µs
respectively.

The warm Vulkan replay spend is concentrated in the fence wait. In separate
timestamped runs its GPU timeline was about 6.8 µs, including both scalar
copies and both dispatches. The ordinary Vulkan path's two dispatch-only
intervals totaled about 4.9 µs. The CUDA event profiles report about 10 µs
for either mode. CUDA event intervals can include enqueue gaps and cannot
be compared directly with the unprofiled 8.56 µs graph wall time. Program
timing suppresses Vulkan's per-dispatch logging but retains its ordinary
timestamp queries. Replay adds timestamps only in the profile runs.

Replay combines fewer completion waits with the hoisted recording and
batches the scalar copies. This experiment does not isolate each of those
changes. CUDA Graph capture needed the modern context and memory entry
points, held constant across the three CUDA arms. A separate legacy driver
control returned 152.61 ms one-shot and 21.95 µs prepared p50. Replay is an
experiment for this fixed trace. Applying it to arbitrary imports requires
establishing dispatch, scalar and host-observation invariants before reuse.

### Reproduce

At baseline `51e65fa29`, build the release compiler and extract the local
bundle into `target/native-bv-replay`. Run `bash target/native-bv-replay/build.sh`,
then `python3 target/native-bv-replay/run.py` on the named device. Run
`python3 target/native-bv-replay/summary.py` to regenerate the timing summary.
The bundle includes all per-process logs, source, generated image hashes,
verification controls and the summary.

- Bundle `target/native-bv-replay/reproduction.tar.gz`
- SHA-256 `cce76293b214784c9ad9ad9bf800659f6ef1cf20b713c169c1760a04f1d7d25e`

- 2026-11-30T13:10:55+01:00 — Finished all eight paired rounds and separate timestamp profiles. The same-GPU output oracles and dropped-dispatch controls passed. Replay reduced warm prepared execution on both backends.
