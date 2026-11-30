---
schema: "codex-work-plan/v1"
created_at: "2026-11-30T18:07:42+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "b47e76f2b03a91293621f661077b527ae4685501"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-11-30-173441-cuda-streaming-transfer-graph.md"]
---

# ptx-image-scalar-effects

## Purpose

Have prepared CUDA upload exactly the projected scalar fields read by qualified signed integer PTX images.

## Approach and alternatives

Record reads during emission and preserve that record alongside the CUDA image. Use it in the prepared runner only. Retain conservative uploads for CUDA images without evidence, including BAD overrides, and keep portable field layouts intact.

An analysis-level touched-field set includes scheduler fields and can also reflect a portable image. Record the scalar load when emitting the CUDA image. A known empty set and missing evidence have distinct meanings.

## Scope and documentation

Add CUDA scalar evidence to the typed PTX image and carry it through standalone, dual-image and raw override routing. The prepared bridge chooses the CUDA table only for the selected image. Preserve the C ABI, existing writeback contracts and conservative non-CUDA uploads. This increment qualifies scalar reads. Array effects and observation pruning have separate proof obligations.

## Verification

- Verify generated metadata, the unused counter and actual scalar-read controls, both hardware lanes, quick, conformance, build, Praetor, determinism and the Clang matrix.

## Results and evidence

The paired fixture retains the same host initializer in both cases. Changing the kernel from a work-item index to a projected scalar must reintroduce exactly one CUDA upload. The initializer changes the scalar after projection seed, so the value oracle detects a missing upload. Logs are under target/ptx-image-scalar-effects/.

## Change history

- 2026-11-30T18:07:42+01:00 — Plan created before implementation.

## Qualification boundaries

The hardware regression runs the same prepared host on CUDA and
Vulkan. The derived CUDA batch contains one dispatch for the
work-item-only variant and one dispatch plus a scalar copy for the
real projection read. Both check every output. The authored BAD
routing test checks that replacing an image drops the scalar evidence.
The streaming gate checks both derived lanes and the deferred Vulkan
behavior. No cross-vendor hardware comparison or throughput claim is
part of this iteration.

## RTX 3060 streaming result

2026-11-30. With synchronous CUDA at the ten-frame observation cadence,
all 31 compute batches went from four commands to two. The two dispatches
remained and the scheduler counter uploads were removed. Both builds
selected CUDA for the same two nodes, used byte-identical device images,
and produced identical output. The streaming gate checked both
observation cadences against the Vulkan oracle and rejected a deliberately
corrupted summary. The before and after traces are under
`target/ptx-image-scalar-effects/`.

| CUDA compute batch | Baseline | Image effects |
| --- | ---: | ---: |
| Dispatches | 2 | 2 |
| Scalar uploads | 2 | 0 |
| Frames checked | 31 | 31 |

Reproduce the stream and the scalar-read control on a system with CUDA
and Vulkan installed. Select the same GPU for both runs.

```sh
bash examples/gpu/streaming/verify.sh target/ptx-image-scalar-effects/release-run
cargo test -p briev-compiler --test abv_runner_parity prepared_cuda_restores_a_real_scalar_read -- --ignored --exact
```

## Qualification results

2026-11-30. Quick passed 4,195 checks and the separate active-source
conformance sweep passed. The ABV integration suite passed 12 tests,
with eight device tests excluded by default. The targeted scalar-read
device test passed separately on CUDA and Vulkan. Both builds passed
with their existing warnings, and Praetor found no new diagnostics
in the edited Rust files. All 13 LLVM determinism cases passed. The
three toolchain workloads passed on the installed Clang 23.1.5 using
the local ratings fixture and synthesized similarity data. Both
streaming SPIR-V images passed Vulkan 1.3 validation.
