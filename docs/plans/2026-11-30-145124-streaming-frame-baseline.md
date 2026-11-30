---
schema: "codex-work-plan/v1"
created_at: "2026-11-30T14:51:24+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "e6723836b1a388a16ddb362028972476bbbc423b"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-11-30-144935-stateful-gpu-streaming.md"]
---

# streaming-frame-baseline

## Purpose

Implement the stateful streaming application and establish its synchronous baseline.

## Approach and alternatives

Use fixed-size unsigned-range integer pixels and a deterministic CPU reference. Compare observation every frame and every ten frames with equivalent background evolution. Use a separate CUDA Graph implementation for the same semantics.

Keep one summary of 16 tile counts so the oracle can detect spatial mismatches. Use device-resident intermediate state and the existing synchronous host contract as the comparison baseline.

## Scope and documentation

Add the workload, host, comparator and instructions under `examples/gpu/streaming/`. Record the derived PTX restriction and existing wait behavior beside the example.

## Verification

- Run the positive and negative oracle, both Briev backends and CUDA Graphs, quick gate, conformance and build; record unavailable devices.

## Results and evidence

Device gates retain the per-backend logs and outputs under `target/streaming-baseline/`. The synchronous baseline is qualified when both observation schedules and the corrupted-reference control pass.

## Change history

- 2026-11-30T14:51:24+01:00 — Plan created before implementation.

## Initial experiment

Use 256 pixels over 31 frames, including a partial final observation group.
Keep the background device-resident and expose it only for the final oracle.
Use the current prepared interface to establish how many waits its synchronous
contract requires. The ten-frame host policy changes readback frequency.
Measure deferred execution separately once its buffer lifetime and error
boundary can be expressed. This follows the [streaming strategy](2026-11-30-144935-stateful-gpu-streaming.md).

## Implementation and evidence

The [streaming example](../../examples/gpu/streaming/README.md) includes
two observation schedules, an independent CUDA Graph implementation and
a device gate. The gate retains artifacts under `target/streaming-baseline/`.
The Briev host observes 16 tile counts and validates all 256 final background
cells. The initial qualification covers Vulkan and independent CUDA Graphs on
the available RTX 3060. The derived CUDA backend refuses the reduction's
indexed reads. The device gate preserves the synchronous execute contract.
There is no performance claim in this increment. Run a matched timing
experiment after establishing an equivalent deferred completion boundary.
