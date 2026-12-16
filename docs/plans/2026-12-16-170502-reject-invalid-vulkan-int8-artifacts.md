---
schema: "codex-work-plan/v1"
created_at: "2026-12-16T17:05:02+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "c6334b6d3740101c7fdc7d63cfd91f5f57fa27a3"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-16-164522-gpu-byte-port-capability-follow-up.md"]
---

# reject-invalid-vulkan-int8-artifacts

## Purpose

Prevent the #281 byte-array build from succeeding with an invalid Vulkan module.

## Approach and alternatives

Use the shared builder integer type lowering for both Bits and protocol-derived integers. Refuse Vulkan 8-bit values until the device path declares and negotiates the required features. Preserve OpenCL Int8 and portable ordinary-width output.

- No alternative selected yet; record any material tradeoff before implementation.

## Scope and documentation

Identify affected files, contracts and documentation before implementation.

## Verification

- The 33-element byte copy compiled at c6334b6d3 and failed spirv-val. Pin a native CLI rejection for a derived UInt8 array and direct builder tests for Bits, OpenCL Int8, and ordinary-width Vulkan. Revalidate prepared SPIR-V, run quick and complementary conformance, build, and check Praetor against baseline.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-16T17:05:02+01:00 — Plan created before implementation.

## Evidence and scope

The new runner test failed on the previous compiler with “byte copy
reported success.” The existing reproducer's image failed spirv-val
because the 8-bit type had no declared capability. Reuse typed scalar
builder lowering for both direct Bits and protocol-derived widths.
OpenCL retains its explicit Int8 capability. The remaining feature
requires a checked device capability, a byte-width import representation,
and unaligned-transfer coverage on hardware. The dedicated DeepSeek
diff request reached the provider output limit. The earlier DeepSeek
byte-port review supplied the fail-closed design and device controls.
Evidence lives under `/tmp/briev-open-work/`.

The GPU architecture documentation records the Vulkan width restriction.
The Rust builder and CLI checks exercise both direct Bits and a derived
array type. Praetor diagnostic signatures in BAD and SPIR-V matched the
baseline.
