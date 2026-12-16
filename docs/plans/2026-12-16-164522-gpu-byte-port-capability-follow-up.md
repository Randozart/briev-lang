---
schema: "codex-work-plan/v1"
created_at: "2026-12-16T16:45:22+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "227bd632e98227650ab187296635f6c879ecc992"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-16-163907-concurrency-gpu-first-integration.md"]
---

# gpu-byte-port-capability-follow-up

## Purpose

Pin the #281 byte-array artifact failure and scope valid device support.

## Approach and alternatives

Use a 33-element UInt8 array copy to distinguish portable storage, arithmetic capabilities, and odd-sized host transfers. Validate every emitted image before selecting it. Resolve per-image feature requirements and typed port widths before authorizing a device dispatch.

- No alternative selected yet; record any material tradeoff before implementation.

## Scope and documentation

Identify affected files, contracts and documentation before implementation.

## Verification

- The current SPIR-V path emits an Int8 type and ArrayStride 1, but spirv-val rejects the missing capability; PTX refuses the byte array as not signed i64. Recheck positive byte copies, exact lengths with odd tails, unchanged adjacent fields, and a driver without the required features. CUDA and Vulkan devices are unavailable in this environment.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-16T16:45:22+01:00 — Plan created before implementation.

## Observed control

The prepared Float32 reduction emitted two valid SPIR-V images.
The UInt8 copy emitted one invalid image, and its typed native import
would also need a byte port representation alongside I64 and F32.
The output and disassembly are in `/tmp/briev-parallel/`. DeepSeek
recommended qualifying the capabilities per image and keeping odd
tails within their logical port length. Prioritize a correct diagnostic
before negotiating the new feature on real devices.
