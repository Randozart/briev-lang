---
schema: "codex-work-plan/v1"
created_at: "2026-12-27T16:24:00+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "38745b053d76c25b552d8a2a7462b008a2d8ff6a"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-27-155851-abv-matrix-layout.md"]
---

# abv-vector-products

## Purpose

Add Vector<T,N> and dimension-checked matrix products to accelerated Briev.

## Approach and alternatives

Use tensor metadata, lower products to ordinary indexed arithmetic with a named destination and verify rectangular examples. Prefer shared typed operations over backend-specific snippets. Document API, diagnostics and limitations in accelerated-briev.md and tensor.bv.


## Scope and documentation

lib/std/types/tensor.bv, analysis desugaring, accelerated-briev.md, GPU examples and ABV runner tests. Keep GPU shape propagation independent of type names.

## Verification

- Probe actual syntax, compare independent numeric oracles on CUDA and Vulkan, reject dimension mismatches, run quick and conformance, IR determinism, toolchain matrix and diagnostic comparisons.

## Results and evidence

The counted operation accepts distinct named buffers and uses a bounded loop independent of matrix size. GPU builds and ten negative controls passed. Device cases check a point, direction and rectangular matrix product. Local verification logs use the product- prefix under the abv-graphics scratch directory.

## Change history

- 2026-12-27T16:24:00+01:00 — Plan created before implementation.

- 2026-12-27T16:34:02+01:00 — DeepSeek reviewed the arithmetic and counter hazards. Separate subagents drafted the example and tests. Integration corrected the direction oracle, added constant guard folding and pinned single-writer, zero-start counters. General chained expressions remain outside the counted form.
