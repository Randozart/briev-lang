# Intrinsic compatibility across Briev dialects

Design direction, 28 December 2026. [SPEC §17.5](../../spec/SPEC.md#175-intrinsic-inventory-and-lane-availability-2026-12-06)
defines availability. This initial ledger records selected examples. The remaining rollout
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
| `dot(a, b)` on compatible Float32 vectors in graphics | `Dot#` produces a scalar through the graphics plan | Also available on host Vec3. No cross-target rounding guarantee. |
| `normalize(v)` on a nonzero Float32 vector in graphics | `Normalize#` produces a direction at the input's evaluation frequency | Zero length is outside the shared domain. |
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

## Spatial mathematics, 28 December 2026

[Host geometry](../../lib/std/geometry.bv) provides three-component Float
values (`Vec3`) and column matrices (`Mat3`) for native and browser code.
[Graphics](../../lib/std/graphics.bv) uses shaped Float32 values. These
representations share formulas, without an ABI or implicit conversion.
Use named functions on the host. See the [operator issue](../../BUGS.md).

| Host | Graphics | Contract for finite, representable inputs |
|---|---|---|
| `add`, `sub`, `mul`, `scale` | `+`, `-`, vector or scalar `*` | Component arithmetic or uniform scaling |
| `dot`, `length` | Same names | Sum of products and Euclidean norm |
| `normalize` | Same name | Unit direction for nonzero length. A computed zero length gives zero on the host. Avoid zero in shaders. |
| `cross` | Same name | Right-handed cross product of two three-component vectors |
| `reflect(i,n)` | Same name | Supply unit n. Subtract twice the projection onto n from i. |
| `mix(a,b,t)` | Same name | Scalar weight, including extrapolation beyond the endpoints |
| `clamp(v,lo,hi)` | Same name | Clamp components between ordered scalar bounds |
| `transform(m,v)`, `compose(a,b)` | `m * v`, `a * b` | Apply the right operand first. A homogeneous 2D translation affects points with final coordinate one. |

Graphics also accepts scalar mix and clamp. Its WebGL2 vector widths are
two through four except for cross. Use matching widths. Avoid nonfinite
inputs and intermediate overflow or underflow, including squared lengths.
No bitwise parity or matching NaN handling is promised.

[Native](../../examples/geometry/native.bv) and [browser](../../examples/geometry/browser.rbv)
run the [same eleven checks](../../examples/geometry/spatial.bv). Zero means
success. The [shader](../../examples/geometry/surface.abv) is a separate
WebGL2 example. Bind clip and a per vertex and b per draw. For constant
a = (0.3, 0.4, 0) and b = (0, 1, 0), expect RGB near (77, 8, 0) on an
eight-bit target. This checks a combined expression, not device-wide parity.

## Remaining rollout

1. Establish contracts for vector and matrix arithmetic, dot and cross products,
   length, normalisation and reflection. Prefer library definitions where existing
   operations suffice. Specify shape errors, precision, overflow, zero, NaN and
   infinity where relevant.
2. [Selective imports](graphics-pipeline.md#share-lighting-with-ordinary-briev)
   now support straight-line helpers from relative `.bv` files. The same
   illumination function runs in native and WASM fixtures and in the
   [WebGL2 readback test](../../tests/graphics_webgl.mjs). Broader host
   modules and cross-module record types remain outside this subset.
3. [Graphics diagnostics](graphics-pipeline.md#diagnostics-and-inspection)
   trace helper calls through imports and identify the requested profile.
   WebGL2 checks live interpolation requirements after evaluation. Other
   dialects and compute backends still need their own compatibility checks.
4. Exercise one lighting helper on native CPU, browser WASM and an actual GPU.
   Compare exact results where required and use justified tolerances elsewhere.
   Include a rejected shape and a forbidden transfer. Test the draw separately.
   For silicon or electronics interpretations, verify the corresponding timing
   or physical constraints instead of assuming numerical parity.

Ars Mutandi's camera, picking and chamber lighting provide a first application.
Only share calculations whose contracts survive the move. A visible change in
lighting or disagreement between a projected point and its picking ray calls
for investigation before adopting the shared helper.
