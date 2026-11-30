---
schema: "codex-work-plan/v1"
created_at: "2026-11-30T13:41:18+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "b502cd22a7e528337af0a38c75a5a5769a91c45b"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-11-30-131434-derive-prepared-command-batches.md"]
---

# checked-prepared-replay

## Purpose

Replay a prepared accelerator execution when the generated command stream proves equivalent to a session-owned recording.

## Approach and alternatives

The live scheduler derives the commands on every execution. Only a single uninterrupted batch is eligible. Compare each semantic command field, including the scalar bytes and kernel identity, against one immutable session-local recording. Fall back to fresh batches on mismatch, host observation, capacity flush or unavailable recording APIs. Own graph staging separately from fresh CUDA staging.

Check equality of the actual generated command stream before reusing a recording. A static dispatch proof could avoid rederiving the stream in a later increment. Cache one uninterrupted stream per prepared session after it repeats. An unknown or differing stream executes as fresh commands.

## Scope and documentation

Update the native import bridge, CUDA and Vulkan runtime adapters, device integration tests, and prepared import documentation. The public API is unchanged. Compare against the synchronous-to-completion fresh batch from the same release build.

## Verification

- Run fresh versus replay A/B on actual generated .bv and .abv images on the same RTX 3060 UUID. Verify replay after changing array contents, fresh fallback for mismatched commands, host reads and queue capacity, and resource close/reopen. Compare paired latency and preparation separately. A repeated lack of paired benefit falsifies the speedup hypothesis for this fixture.

## Results and evidence

Pre-build evidence is in `target/checked-replay-ab/`. Production timings and verification logs will be kept under `target/checked-replay/`.

## Change history

- 2026-11-30T13:41:18+01:00 — Plan created before implementation.

- 2026-11-30T13:43:03+01:00 — The six paired pre-build rounds used the same generated Briev host IR and images on RTX 3060 UUID c00ac391-7cb7-eac6-47b0-e42fa5dbcbff. Fresh versus recorded median p50 was 21.99 versus 15.15 µs on Vulkan (1.46× paired), and 10.90 versus 8.57 µs on modern-context CUDA (1.26× paired). Both arms checked the two input epochs and the actual recording counts. Production equality will compare command kind, order, scalar offset/width/value and dispatch handle/extent, with session ownership establishing stable driver, layout and binding lifetime. After a launch attempt fails, report an error without retrying the commands.

- 2026-11-30T13:48:01+01:00 — Implementation records only after the second matching uninterrupted execution. An observed device value, capacity flush or scalar fallback excludes that execution from recording. A session owns one exemplar and recording. Changed array values at the same addresses can reuse it. Fresh and recorded CUDA paths have distinct pinned scalar staging and a thread-local capture. Vulkan uses a dedicated reusable command buffer and the same command encoder as fresh batching. Test exact C command comparison with CBMC, replay after a changed upload, close and reopen, host-observation and capacity fallbacks, unavailable recording, and forced scalar mismatch. Run the quick gate, complementary full source conformance, native and release builds, device suites, Praetor, image validation, IR determinism and Clang matrix. The release A/B reports cold recording separately from warm execution.

## Release A/B

Both APIs ran the same generated native Briev host and two-stage stdlib
reduction on RTX 3060 UUID `c00ac391-7cb7-eac6-47b0-e42fa5dbcbff`. The
benchmark control disables recording in the generated bridge and uses the
same release driver, context, and images. Eight paired rounds alternated
mode and backend order. Every process ran two epochs with different data
and weights and checked all 64 partials and both final values. Each epoch
ran 256 executions and excluded the first eight from warm statistics.

| Backend | Fresh p50 / p95 | Replay p50 / p95 | Paired median | Replay faster |
|---|---:|---:|---:|---:|
| Vulkan | 26.50 / 31.46 µs | 16.75 / 17.73 µs | 1.60× | 8/8 |
| CUDA | 14.39 / 16.21 µs | 10.40 / 11.58 µs | 1.37× | 7/8 |

The table aggregates per-process p50 and p95 values by median. The paired
speedup takes the median of within-round p50 ratios. Vulkan's paired range
was 1.24–1.74×. CUDA's was 0.95–1.95×. Measurement brackets `gpu.execute()`,
including proof comparison and completion, with upload and readback outside
that interval. Recording during the second eligible call took a median
41.25 µs on Vulkan and 282.51 µs on CUDA. At the median warm savings those
costs correspond to roughly four and seventy warm executions respectively.
The same short prepared session can therefore cost more overall when it
records.

The instrumented host confirmed replay after changing uploaded array bytes.
Forced scalar mismatch and unavailable recording went through fresh batches.
The host-observation fixture emitted two fresh submissions and zero replay
launches. The 66-dispatch fixture emitted 64, 64 and 4 commands over fresh
submissions and verified all 32 results. Both drivers released the recording
and opened a new prepared session in the device suite. CBMC checked the
actual command comparator against symbolic kinds and operands. The two
embedded Vulkan images passed SPIR-V validation.

Replay checks the command stream on every invocation. A prepared session
owns one reusable recording and borrows its device bindings until close.
An attempted replay failure poisons the session because device effects may
already have occurred.

The local bundle `target/checked-replay/release-reproduction.tar.gz`
contains the release harness and logs, image hashes, forced fallback
controls and comparator proof. With the release compiler built from this
implementation, extract the bundle into `target/checked-replay/`. Run
`bash target/checked-replay/release-measurement/build.sh` followed by
`python3 target/checked-replay/release-measurement/run.py`.

Bundle SHA-256 `2b5787a911dcc877937586e7bc9b3ce6ddcf569c3067d4f923d3fe1ff7a33e58`.

- 2026-11-30T14:03:34+01:00 — Implementation committed as a09f5d24f. The quick suite passed 4193 tests. Full source conformance, the debug and release builds, seven hardware tests per driver, CBMC operand comparison, SPIR-V validation and all 13 IR determinism cases passed. The Clang matrix passed its available workload and skipped two cases requiring u.data. Praetor diagnostics matched the baseline. The malformed-recording and guard/capacity controls used fresh batching and verified correct output.
