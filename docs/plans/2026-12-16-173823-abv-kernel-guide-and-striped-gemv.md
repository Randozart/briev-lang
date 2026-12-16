---
schema: "codex-work-plan/v1"
created_at: "2026-12-16T17:38:23+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "e594cafff89e7f1450c3d2949159013337619d1b"
supersedes: []
superseded_by: []
related: []
---

# abv-kernel-guide-and-striped-gemv

## Purpose

Explain the counted device execution model for #284 and give readers a striped GEMV with a host oracle.

## Approach and alternatives

Use a four-row kernel with explicit integer row and lane arithmetic. Show the flat CUDA mapping of this image and qualify the row and stripe examples as logical work sets. Link the prepared lifecycle reference and keep the combine on the host.

- No alternative selected yet; record any material tradeoff before implementation.

## Scope and documentation

Identify affected files, contracts and documentation before implementation.

## Verification

- Check all examples and guide links; inspect flat CUDA geometry and integer address arithmetic; assemble dumped PTX with ptxas; validate Vulkan 1.3 SPIR-V; compile the typed native caller; run on device when available. Run quick, complementary conformance, cargo build, and the changed example directory diagnostic checks.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-16T17:38:23+01:00 — Plan created before implementation.

## Implementation boundary

DeepSeek 4.1 Flash proposed a 32-stripe work set and host combine. Use
four rows of 64 values with two products per item. The host checks both
the individual partials and the assembled rows, including distinct lane
and row values. This leaves subgroup reduction as an independent example.

The untyped division/remainder variant emitted invalid PTX. Some other
operators assembled but lacked an instruction defining the array index.
The example uses a typed quotient and subtraction, and its dumped PTX
has a definition for each address input. The guide distinguishes flat
thread geometry from cooperative block-per-item geometries.

The guide and example paths are linked from the GPU architecture reference.
Verification outputs are in `/tmp/briev-open-work/gemv-probe/`. A hardware
run must confirm the oracle before citing device parity or performance.
