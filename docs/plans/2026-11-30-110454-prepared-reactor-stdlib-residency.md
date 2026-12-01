---
schema: "codex-work-plan/v1"
created_at: "2026-11-30T11:04:54+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "74907ceda59f14d6fc3daf3aafbcc9e721e7519e"
supersedes: []
superseded_by: []
related: []
---

# prepared-reactor-stdlib-residency

## Purpose

Measure the cost of intermediate host round trips in three dependent stdlib GPU operations on the same RTX 3060.

## Approach and alternatives

Use identical Briev-generated operations, reusable allocations and recorded dispatches. Compare one upload and final readback against intermediate round trips. Keep FP32 input, output, completion and correctness requirements fixed at two sizes. Lack of a consistent paired gain refutes a latency benefit for the tested workload.

- No alternative selected yet; record any material tradeoff before implementation.

## Scope and documentation

Identify affected files, contracts and documentation before implementation.

## Verification

- Check UUID on both APIs, geometry from generated images, changing-input CPU oracle, and negative controls. Record transfer counts, bytes, warm percentiles, and method. Experiment only, no public API changes.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-11-30T11:04:54+01:00 — Plan created before implementation.

## Executed experiment, 30 November 2026

The fixture imports [std/numeric.bv](../../lib/std/numeric.bv). Each of three separate nodes calls its FP32 matmul! composite on a matrix with four columns. Each output row becomes the next node's input row. The 4 × 4 weight matrix is uploaded at preparation and reused. All schedules reuse allocations, pipelines and recordings and accept changing input. The final array is published before returning. No kernel fusion occurs. This exercises one operation composed three times in a sequential, single-invocation-at-a-time prepared executor. The public native import lifecycle remains a separate implementation decision.

| Schedule | Submissions and host completions per invocation | Full-array uploads / readbacks |
|---|---:|---:|
| Separate prepared calls | 3 | 3 / 3 |
| Single recording with host-buffer round trips | 1 | 3 / 3 |
| Single resident recording | 1 | 1 / 1 |

Both controls use pinned or coherent staging for intermediates. The separate-call control waits after each dispatch. The single-recording control copies the intermediate into host-visible staging and immediately uploads the same bytes in queue order. Neither adds a CPU copy of intermediate results to a caller array. Vulkan uses explicit dependencies and a reusable command buffer per submission. CUDA uses a captured graph per submission. Timing includes caller input staging, all submissions and waits, and final output publication. The single-recording control also incurs dependencies associated with its extra copies.

## Device evidence

RTX 3060 UUID c00ac391-7cb7-eac6-47b0-e42fa5dbcbff. Twelve paired process rounds with rotating and reversed schedule order per size. Each process took eight warmups and 64 clean timed calls. The table gives medians across process p50s and p95s in microseconds.

| FP32 elements | Backend | Separate p50 / p95 | Single with round trips | Resident | Separate / resident p50 |
|---:|---|---:|---:|---:|---:|
| 4,096 | Vulkan | 95.89 / 111.56 | 54.01 / 70.37 | 40.73 / 55.73 | 2.35× |
| 4,096 | CUDA | 57.96 / 61.00 | 52.63 / 66.51 | 20.60 / 21.32 | 2.81× |
| 65,536 | Vulkan | 284.98 / 327.88 | 200.89 / 226.03 | 155.81 / 195.84 | 1.83× |
| 65,536 | CUDA | 211.07 / 224.97 | 208.41 / 220.86 | 92.90 / 96.39 | 2.27× |

Residency won every paired round against each control. It saves four array copies per call, or 64 KiB and 1 MiB of logical transfer traffic at the two sizes. At the large size, one submission still saved 45.08 µs on Vulkan and 115.51 µs on CUDA by keeping intermediates on-device. These end-to-end differences include synchronization associated with the copies. Median setup including context/device creation, pipeline or module setup, weight upload and recording was 160–162 ms for resident Vulkan and 118–121 ms for resident CUDA, reported separately from warm calls.

All 10,368 warmup and timed calls passed an independent full-array CPU oracle. Inputs change every call and the integer-valued FP32 results are exactly representable. Dropping the first producer failed all twelve geometry/backend/schedule controls. Vulkan shaders passed SPIR-V validation and executed with 256-thread groups. The automatically derived CUDA image hit an illegal access at synchronization for 4,096 elements. The CUDA measurements therefore use the same three stdlib nodes with named bad<ptx> variants implementing the same four-term row products, compiled to sm_86 with 64-thread blocks. Within each backend, kernel images and geometry are fixed across all three schedules. The timing comparison isolates residency within a backend. It cannot establish relative compiler-generated kernel quality across backends. See [bug record](../../BUGS.md#2026-11-30--derived-cuda-image-faults-in-the-four-column-stdlib-matmul-chain-open).

The local evidence bundle is `target/prepared-stdlib/reproduction.tar.gz`. It contains the prepared executor, both sizes of the portable and dual-image fixtures, the variant generator, setup and measurement scripts, and raw logs. Extract at the repo root of the baseline revision, build the release compiler, run `bash target/prepared-stdlib/build.sh`, then `python3 target/prepared-stdlib/run.py` on the named device. The benchmark experiment kept generated artifacts in target/. No compiler, driver or public API changes were required. Related [fusion experiment](2026-11-30-105725-reactor-fusion-four-way.md).

For a public prepared object, qualify device and buffer ownership, failure and reuse, and an explicit host observation boundary. The measured benefit applies when intermediate results can remain device-private.

Bundle SHA-256: `c00572ba48a7a28441baa24716703b697a618ccb6b0e8592f147a6872710a864`.

- 2026-11-30T11:10:19+01:00 — Device comparison complete. The authored CUDA variant passed, and the derived CUDA failure is recorded in BUGS.md.
