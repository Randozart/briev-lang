# Intrinsic compatibility across Briev dialects

Design direction, 28 December 2026. [SPEC §17.5](../../spec/SPEC.md#175-intrinsic-inventory-and-lane-availability-2026-12-06)
defines availability. This initial ledger records selected examples. The rollout
below is proposed.

## What travels with an expression?

Consider lighting a stone wall. A CPU test and a fragment shader can both
take the dot product of a surface normal and a light direction. They can agree
on the mathematics even when one uses scalar instructions and the other
uses a shader builtin. The order of rounding may differ.

Getting that normal onto the surface is a separate question. Normalising **after**
interpolation generally gives a different result from interpolating normalised
vectors. A compiler moving the operation across that boundary would change
the lighting. A CPU test of the dot product cannot verify the transfer.

Classify each use by its contract.

- **Shared mathematics** preserves mathematical intent across compatible inputs.
  Each backend documents its evaluation and error bounds.
- **Execution-specific operations** require a capability such as rasterisation.
  A scalar identity function cannot stand in for a transfer across a triangle.
- **Domain interpretations** give familiar notation meaning within a particular
  system. In Silicon Briev (`.sbv`), ask which circuit produces a value, at what
  width and on which cycle. In Electronics Briev (`.ebv`), ask whether a
  relationship between physical quantities holds with the declared units and
  connectivity. Neither question establishes support for a particular intrinsic.
  Document each interpretation before allowing a shared helper to rely on it.

## Initial ledger

| Expression and context | Meaning and implementation | Boundary |
|---|---|---|
| `dot(a, b)` on compatible Float32 vectors in graphics | `Dot#` produces a scalar through the graphics plan | Candidate for shared mathematics. No cross-target rounding guarantee here. |
| `normalize(v)` on a nonzero Float32 vector in graphics | `Normalize#` produces a direction at the input's evaluation frequency | Specify zero and exceptional inputs before claiming portable behaviour. |
| `raster(clip, value)` in a graphics draw | `Raster#` relates vertex payloads to covered fragments under the selected interpolation rule | Requires geometry and a live clip position. No ordinary scalar fallback. |

Follow the [library wrappers](../../lib/std/graphics.bv) through
[graphics dispatch](../../src/graphics/mod.rs) and the
[planner](../../src/graphics/plan.rs). The [WebGL2 guide](graphics-pipeline.md)
describes the supported subset and the [graphics tests](../../tests/graphics_plan.rs)
cover accepted and rejected draws. The [ordinary registry](../../src/intrinsic_signatures.rs)
is a separate source of evidence.

For each new entry record the public spelling and primitive if any, dialect,
backend, input and result shapes, units, meaning, evaluation frequency or
timing, effects, lowering, numerical guarantees and exceptions. Label support
as proposed, implemented, tested or rejected with a source or fixture for the
claim. Leave unexamined combinations unknown. An emitted shader and a result
measured on a device are different evidence.

## Proposed rollout

1. Establish contracts for vector and matrix arithmetic, dot and cross products,
   length, normalisation and reflection. Prefer library definitions where existing
   operations suffice. Specify shape errors, precision, overflow, zero, NaN and
   infinity where relevant.
2. Admit compatible pure helpers from ordinary `.bv` modules into `.abv` graphics.
   Check the reachable calls, types and effects at the use site. Purity alone
   cannot supply a missing execution capability.
3. Diagnose the first incompatible operation with the call path, requested
   target, missing guarantee and a remedy. For example, pass a sampled normal
   into a shared lighting helper and leave the transfer in the draw.
4. Exercise one lighting helper on native CPU, browser WASM and an actual GPU.
   Compare exact results where required and use justified tolerances elsewhere.
   Include a rejected shape and a forbidden transfer. Test the draw separately.
   For silicon or electronics interpretations, verify the corresponding timing
   or physical constraints instead of assuming numerical parity.

Ars Mutandi's camera, picking and chamber lighting provide a first application.
Only share calculations whose contracts survive the move. A visible change in
lighting or disagreement between a projected point and its picking ray calls
for investigation before adopting the shared helper.
