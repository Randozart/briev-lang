---
schema: "codex-work-plan/v1"
created_at: "2026-11-30T08:29:06+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "9f29c7b41e97cc3519b2bdb6557db28e3ad4217a"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-11-30-080303-abv-host-ergonomics.md"]
---

# abv-typed-native-call

## Purpose

Call a generated .abv reactor from a native host through named typed buffers and structured completion.

## Approach and alternatives

Compile the generated runner in library mode using the same scheduler as the CLI. Validate requested bindings against a generated table before touching GPU state. Stage inputs in private state and publish outputs only after checked readback. Each serial call starts from a fresh initialized reactor, owns the runtime for the duration of the call and shuts it down before returning.

- Persisting device state across calls would currently risk stale projections because the runtime is process-global. A fresh lifecycle gives deterministic reset semantics before a persistent session API. Hand-dispatching kernels would bypass reactor guards.

## Scope and documentation

Generated runner, staged C header, runtime failure/reset paths, native host tests and guide. First surface is a single generated module at a time, serial calls, qualified ordinary kernel schedules and one-dimensional signed 64-bit and Float32 buffers.

## Verification

- Test with real CUDA and Vulkan, two calls with different inputs, every output, inactive node zeroes, invalid names/types/counts, and a failed dispatch preserving caller output. Verify standalone runner compatibility, packaged artifacts, quick and conformance, Praetor and backend checks. A failure to reject an invalid binding before GPU initialization or any stale output falsifies the design.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-11-30T08:29:06+01:00 — Plan created before implementation.

- 2026-11-30T08:40:20+01:00 — Device checks pass on CUDA and Vulkan for signed 64-bit and Float32 buffers, repeated calls, bind-time rejection before any initialization, and no caller output change after injected failure. A separate case proved both values survive device-slot reuse, and an in-place read-modify-write buffer also passed. Calls initialize and close the device separately so no hidden resident values cross call boundaries. Host mode checks readback before any later node can reuse a projection. The CLI and native entry share the generated scheduler. Evidence is under target/abv-native-call/final/.

- 2026-11-30T08:44:42+01:00 — Verified the C example from an unpacked local release candidate on CUDA and Vulkan, with 11 and 42 as the observed endpoints. The quick gate passed 4,190 tests and the complementary conformance sweep passed. The debug build added no warnings. Praetor reported zero new findings relative to the recorded baseline. All 13 full determinism cases and the installed clang matrix passed. The 4096-cubed f16 device gate passed exact and patterned inputs on both lanes, and the host projection-reuse probe passed with undefined-behavior sanitization enabled. Logs and the verified source hashes are in target/abv-native-call/final/.
