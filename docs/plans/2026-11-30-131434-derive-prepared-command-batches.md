---
schema: "codex-work-plan/v1"
created_at: "2026-11-30T13:14:34+01:00"
timezone: "Europe/Amsterdam"
status: "active"
baseline_commit: "bb91991335d021ccc09c0dd0f6acb37650228322"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-11-30-130107-native-bv-residency-replay.md"]
---

# derive-prepared-command-batches

## Purpose

Derive bounded ordered device-command batches during prepared .abv scheduling and submit once per batch before adding replay.

## Approach and alternatives

Use generated guards and reflected scalar bindings to emit commands in scheduler order. An observed device value, command capacity, or execution completion drains the pending batch. Preserve snapshots and order storage access. Vulkan records a fresh command buffer and CUDA enqueues on one stream. Preserve the existing synchronous path where a batch-capable CUDA context is unavailable.

Derive the stream as the generated scheduler interprets guards. A topological dependency graph alone cannot decide which dynamic guard fires. Keep synchronous dispatch for CUDA sessions without ordered asynchronous transfers.

## Scope and documentation

Update the generated native-import scheduler bridge, internal driver interfaces, and integration tests. Document the read boundary and fallback in the accelerator guide and architecture notes. The public Briev calls and import syntax stay the same.

## Verification

- Benchmark an A/B on actual generated host LLVM and GPU images before code changes. Compare ordinary prepared versus fresh batching on the same RTX 3060. Verify changing inputs, guards observing intermediate values, repeated executions, output correctness, submission counts, and repo gates. If the fresh-batch A/B fails to improve latency, reject the performance hypothesis.

## Results and evidence

Pre-build evidence is in `target/prepared-batch-ab`. Final generated-host measurements and repository verification logs are in `target/derived-batch`.

## Change history

- 2026-11-30T13:14:34+01:00 — Plan created before implementation.

- 2026-11-30T13:15:44+01:00 — Pre-build A/B against the actual generated .bv host IR and embedded .abv images on RTX 3060 UUID c00ac391-7cb7-eac6-47b0-e42fa5dbcbff. Six paired rounds with verified epoch endpoints. Vulkan ordinary 94.32 µs versus fresh recording 22.41 µs, paired 3.84×. CUDA with modern context in both arms 14.79 versus fresh ordered stream 10.90 µs, paired 1.35×. Logs in target/prepared-batch-ab. Implement a bounded command stream from the generated scheduler, with scalar snapshots and fences at device observations and execute completion. Vulkan freshly records inline scalar updates and dispatches. CUDA submits to one stream and uses pinned per-command scalar slots when its modern context is available.

## Implementation and acceptance

The ordered stream contains scalar snapshots and dispatches with kernel
handles and extents. The queue stores at most 64 commands. A host read of a
device element drains the prefix before observing the element. A full queue
drains before accepting another command. A successful execution drains the
tail before publishing the result. This derives a fresh stream from the
reactor's current state on every invocation. Vulkan records the stream into
one command buffer per batch, including inline scalar updates and explicit
transfer/compute dependencies. CUDA enqueues onto one ordered stream and
waits once per batch. Distinct pinned slots hold scalar snapshots until CUDA
completes. Preparation can use the legacy synchronous context if the modern
context is unavailable.

The final gates are the repository quick suite, complementary source
conformance, native build, device import suites, generated image validation,
IR determinism, and the toolchain matrix. Praetor compares changed source
directories to their pre-change output. Capture the matched timing controls
on the same physical RTX 3060, with exact result and batch-length checks
before interpreting times. Evidence lives under `target/derived-batch/`.

## Candidate A/B

The instrumented build used a generated `.bv` caller with the two-stage
stdlib dot example. The control disables batching after preparation so
both arms use the same GPU images and the same driver context. Each process
ran two epochs with different data and weights, checked every partial and
final result after both epochs, and measured 248 warm calls per epoch.
Qualification runs also checked a single invocation for each epoch. The
instrumentation verified two separate dispatch waits for each control
execution and four generated commands in one batch for each candidate
execution.

| Backend | Synchronous p50 / p95 | Fresh batch p50 / p95 | Median paired speedup | Rounds won |
|---|---:|---:|---:|---:|
| Vulkan | 84.07 / 92.14 µs | 20.79 / 23.47 µs | 3.89× | 8/8 |
| CUDA | 13.60 / 15.10 µs | 9.84 / 10.35 µs | 1.37× | 6/8 |

The Vulkan control spent 45.80 µs in scalar transfers, 9.07 µs recording
dispatches, 6.38 µs submitting work and 20.83 µs waiting. Fresh batching
spent 4.71 µs recording, 2.93 µs submitting and 12.89 µs waiting. Inline
scalar copies are inside the latter intervals. CUDA replaced about 4.06 µs
of synchronous scalar copies and 6.02 µs of dispatch waiting with 6.80 µs
of stream enqueue time and 2.95 µs of final wait. Values are independently
aggregated and can differ from the total. Waits include device execution.
Paired CUDA ratios ranged from 0.89× to 1.45×. No command stream was replayed.

The candidate benchmark sources and logs are bundled in
`target/derived-batch/reproduction.tar.gz`. On the implemented source,
build the release compiler, extract that bundle under
`target/derived-batch/measurement/`, then run its `build.sh` and `run.py`.
