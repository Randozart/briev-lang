# Graphics in Accelerated Briev

**Decision of 27 December 2026. Staged for implementation.**
[SPEC §9.9](../../spec/SPEC.md#99-graphics-evaluation-and-rasterisation-staged)
defines the language contract. [GPU decision D32](gpu-syntax-decision-record.md#d32--infer-graphics-stages-from-bindings-and-rasterisation)
supersedes stage-first authoring proposals. D31 in that record governs
admission of new syntax. See the [decision plan](../plans/2026-12-27-170102-inferred-graphics.md)
and [current compute support](features/accelerated-briev.md).

## Inspect a draw today

The frontend checks a graphics module and its selected helpers.
Run these commands from the repository root with a current compiler.

```sh
target/debug/brievc check examples/gpu/graphics/lighting.abv
target/debug/brievc explain graphics examples/gpu/graphics/paint.abv --entry paint --vertex clip,tint
target/debug/brievc explain graphics examples/gpu/graphics/lighting.abv --entry shade --vertex position,normal --instance model --draw projection,light
target/debug/brievc explain graphics examples/gpu/graphics/surface.abv --entry shade --vertex clip,s --draw light --target webgl2
```

In [paint](../../examples/gpu/graphics/paint.abv), replace
`--vertex clip,tint` with `--vertex clip --draw tint` to see the same colour
input change frequency. In [lighting](../../examples/gpu/graphics/lighting.abv)
the projection times model varies per instance, the position transform per
vertex, and normalisation and illumination per fragment. Each numbered result
lists its operands in source order. The listing reports logical frequency.
It makes no claim that an instance expression executes exactly once on hardware.

- `check` checks shapes and primitives in each definition without a draw.
  `explain graphics` requires each parameter of the chosen entry exactly once.
  It checks the reachable graph with those bindings and requires one live clip
  source. Share a clip binding across transfers. Equivalent but separately
  computed positions are currently rejected.
- Use selective imports from the compiler's bundled
  [graphics module](../../lib/std/graphics.bv) and
  [tensor declarations](../../lib/std/types/tensor.bv). Aliases work.
  This inspection profile uses the Briev lexer, parser and tensor metadata
  with a restricted import environment. Rebuild the compiler after changing either bundled library.
  Custom library roots, plugins and arbitrary module imports are outside it.
- Use ordinary typed parameters, simple local `let` bindings, nonrecursive
  pure helpers, [returning guards and matches](#structured-decisions) and a final
  `term`. The current limits are 32 nested calls, 32 nested choices and
  8192 expression visits per root. Shapes include scalars, Float32 column
  vectors and matrices with dimensions 1 through 4. Scalar and vector transfers
  carry interpolation requests. Matrix products check inner dimensions.
- The current draw assumes triangles and one inferred colour result.
  General control flow, derivatives, automatic packing and multi-attachment draws
  remain staged. Use `build` to generate shader sources. See the
  [CLI tests](../../tests/graphics_plan.rs) for rejection cases.

## Share lighting with ordinary Briev

The [shader](../../examples/geometry/shared.abv) and the
[host checks](../../examples/geometry/spatial.bv) both import
[lighting.bv](../../examples/geometry/lighting.bv). The helper takes a
cosine and an ambient fraction. The shader computes the cosine after
rasterisation, so the helper arithmetic runs per fragment. A host test
can pass a cosine directly without constructing a triangle.

```sh
target/debug/brievc check examples/geometry/shared.abv
target/debug/brievc explain graphics examples/geometry/shared.abv --entry shade --vertex clip,normal --draw light
```

Look for the fragment dot product followed by the arithmetic of
`illumination` and its local helper `wrapped`. A cosine of 0.5 with
ambient 0.25 yields 0.8125, or 207 on an eight-bit channel.

- Use a selective literal import such as `import { gain: illumination } from "./lighting.bv";`.
  Resolve `./` and `../` from the importing file. Each file has its own names.
  Only selected definitions enter the caller's scope. Local helpers can call
  each other and import other files. Rebuild the draw after editing any helper.
- The module may contain imports, records and definitions. Keep host state,
  nodes and transactions in the caller's host module. Each reached function
  must fit the pure graphics subset. Explicit contracts are rejected
  because this path cannot discharge them. Records stay local to their module.
  Type and execution frequency follow each call's arguments.
- The compiler rejects cycles and bounds loading to 16 nested imports and 64
  distinct helper files per draw module. The call and expression budgets above
  span module boundaries. Standard graphics and tensor imports remain bundled.
  These imports apply to graphics, not native compute kernel selection.

## Build a WebGL2 draw

Use the same entry and input rates as `explain graphics`. The two commands
share the typed operation graph, liveness analysis and interface checks.
The compiler emits GLSL ES 3.00 from the checked operations in each stage.
A computation shared by both stages can appear in both shaders.

```sh
target/release/brievc build examples/gpu/graphics/paint.abv --target webgl2 --entry paint --vertex clip,tint --out target/graphics
target/release/brievc build examples/gpu/graphics/lighting.abv --target webgl2 --entry shade --vertex position,normal --instance model --draw projection,light --out target/graphics
target/release/brievc build examples/gpu/graphics/surface.abv --target webgl2 --entry shade --vertex clip,s --draw light --out target/graphics
glslangValidator -l target/graphics/paint.vert.glsl target/graphics/paint.frag.glsl
node tests/graphics_webgl.mjs target/release/brievc
```

The [browser test](../../tests/graphics_webgl.mjs) needs Node, Playwright
and Chromium with WebGL2. Set `PLAYWRIGHT_MODULE` and `PLAYWRIGHT_EXECUTABLE`
to use local installations. It links generated pairs, checks an incompatible
pair fails and reads pixels after changing colour, geometry and instance data.

By default the compiler writes to the working directory. Each source stem
owns four files, for example `paint.vert.glsl`, `paint.frag.glsl`,
`paint.bindings.json` and `paint.host.json`. Use separate directories for different draws from
the same stem. Compilation finishes before publication. Files are staged
together and a failed replacement attempts to restore previous outputs.
Concurrent readers can observe intermediate states during the four renames.

The version 1 `bindings.json` manifest describes a triangle draw. Bind by the supplied
names and locations, since generated identifiers can change between builds.

* Each attribute has a source path, GLSL name and type. For a tightly packed
  Float32 stream, bind column `i` to `location + i` with `components` floats,
  `strideBytes` stride, `i * columnBytes` offset and the listed divisor.
  Repack row-major data into columns. A Briev matrix with R rows and C
  columns becomes GLSL `matCxR`. Upload matrix uniforms with transpose false.
* Uniforms list a source path, name, type and consuming stages. Resolve
  their names on the linked program. Varyings describe the shared stage
  interface. The fragment colour output occupies location zero.
* For a one-based GLSL line L at or after `sourceMap.firstLine`, index
  `sourceMap.vertex` or `sourceMap.fragment` at L minus that first line.
  A number points to the corresponding `%id` in the draw report. Null marks
  scaffolding. This map covers emitted operations. Parameter positions are recorded separately.

### Typed host descriptor

The [descriptor emitter](../../src/graphics/plan/host.rs) derives version 1
`host.json` from the same resolved draw. After building lighting above,
verify it against the current source, options and compiler with

```sh
target/release/brievc build examples/gpu/graphics/lighting.abv --target webgl2 --entry shade --vertex position,normal --instance model --draw projection,light --out target/graphics --check-bundle
```

This recompiles in memory and compares all four files byte for byte.
It reports the first missing or stale file and writes nothing. Rebuild
without `--check-bundle` to replace the bundle. Keep the inputs and output
directory stable during verification and use.

* The header records the entry, target, profile, topology and binding ABI.
  Each `fields` entry describes one flattened input in declaration order.
  Its path, canonical type and rate come from the plan. The one-based
  `parameter` line and character column identify the entry parameter,
  shared by all leaves of a record.
* In lighting, `model` at line 5, column 12 is an instance-rate
  `Matrix<Float32,4,4>`. Its four columns each occupy 16 bytes, for
  64 bytes per instance. The layout describes packed upload data.
* `stages` records compiler demand. Unused leaves have `unused` and null
  layout and binding. A live binding is a plan value ID scoped to this
  build. Join on the field path to find the device declaration in
  `bindings.json`. The driver can still remove inputs during linking.
* `blake3` fingerprints both shader texts and the binding manifest.
  `sourceGraph` includes the source bytes and recursively ordered import
  names and digests, including bundled declarations. A comment-only helper
  edit invalidates the descriptor even when the shaders are identical.
  Relocating the tree with unchanged import spellings preserves the bytes.

The [CLI tests](../../tests/graphics_plan.rs) cover source positions,
rectangular matrices, stale dependencies and failed publication.

## Import a draw into an RBV page

The [complete page](../../tests/fixtures/webgl_import.rbv) selects an entry
and renames it to keep its own `paint` transaction. The new name is on
the left. The relative path starts at the importing page.

```briev
import { makePaint: paint } from "../../examples/gpu/graphics/paint.abv";
```

Open the canvas with `gl_open`, then call `makePaint(ctx)` once per program.
The result is a WebGL program handle. On zero, read `gl_log()` immediately.
Bind data and draw as below. The compiler provides the standard `gl_program`
binding for the constructor. Keep that name free or import it directly
from `std/web/webgl.bv`.

```sh
target/release/brievc check tests/fixtures/webgl_import.rbv --vertex clip,tint
target/release/brievc build tests/fixtures/webgl_import.rbv --vertex clip,tint --out target/graphics
```

Open the resulting HTML and click Draw. The triangle covers the canvas
in dark red. The default HTML contains the shaders, live bindings and
typed descriptor. The descriptor travels in the manifest's `host` field.
Its bindings digest refers to the standalone manifest before embedding.
The [browser test](../../tests/webgl_host.mjs) copies only HTML into a new
directory, disables networking and samples a pixel before and after a
transitive helper edit.

Supply each parameter once with `--vertex`, `--instance` or `--draw`.
For multiple draws qualify **every** parameter by the local name, as in
`--vertex makePaint.clip,makePaint.tint,shade.position,shade.normal
--instance shade.model --draw shade.projection,shade.light`.
Select each source entry once. Rebuild after editing the page, shader
or helper. The compiler resolves these imports in memory from the RBV
root. This initial interface covers single-page CLI builds and checks.
Folio watch integration and compile-time checks on individual `gl_bind`
calls remain future work.

## Draw from Briev

The [G7 proposal](typed-graphics-host.md) describes typed shader imports
and explicit grouped submissions. The API below is available today.

Import the functions you use from [std/web/webgl.bv](../../lib/std/web/webgl.bv).
The [browser module](../../lib/glue/web/webgl.js) ships through ordinary
`frgn` imports. The game supplies the canvas, geometry and draw decisions.

1. Call `gl_open("scene")` with a canvas ID. Opening the same canvas again
   returns its existing context handle. The module assumes exclusive use
   of this WebGL2 context and sets the viewport to the full drawing buffer.
2. Pass both shader texts and the binding manifest as strings to
   `gl_program(ctx, vertex, fragment, bindings)`. Each program owns a vertex
   array and its attribute buffers. The host checks active shader inputs
   against the manifest. Verify the bundle before packaging, since
   reflection cannot detect every stale path or change of divisor.
3. Allocate zeroed staging storage with `gl_data(ctx, count)` for 1 to
   16,777,216 Float32 values per allocation. Fill it using
   `gl_put(data, index, value)` with zero-based indices and finite values.
   `gl_bind(program, "clip", data)` copies a whole stream or one uniform by
   its source path. Use column order for matrix data. Bind every active
   input before drawing. Rebind to upload changes. Staging data may be
   released immediately after upload. Scalar writes cross the WASM boundary
   individually, so retain static GPU buffers between frames.
4. Use `gl_clear(ctx, red, green, blue, alpha)` when starting a fresh frame.
   `gl_draw(program, vertices, instances)` draws complete triangles with
   positive counts and checks each stream has enough records.
5. Call `gl_release(handle)` on unused resources. Releasing a context
   retires all its children and listeners. Browser context loss also
   invalidates children. After restoration `gl_ready(ctx)` returns true
   again. Recreate programs and upload the data again.

Handles are positive wasm32 integers. Creation returns zero on failure.
Other operations return Bool. Read `gl_log()` immediately after failure
for a diagnostic, including shader or linker errors. The next operation
clears the log. Handle checks enforce resource kinds and context ownership
at runtime. Browser effects cannot be undone by transaction rollback.

### Checked uniform groups

Import `gl_stage`, `gl_commit` and `gl_discard` from `std/web/webgl.bv`.
Bind geometry first. On one live program, stage each changing uniform
once. Each stage copies its values immediately, so the same data handle
can be refilled or released. See the [compiled fixture](../../tests/fixtures/webgl_group.rbv).

* Check each stage. On failure read `gl_log()` before calling
  `gl_discard(program)`. A rejected append poisons the pending group.
  A pending group blocks immediate bind and draw on that program.
* Call `gl_commit(program)` before clearing. It uploads in stage order
  and checks the group once. On upload failure read the log and retry
  the same commit, even if the camera has stopped moving. The snapshots
  are sealed. Alternatively discard and rebind **all** affected inputs.
  A queued device error may also fail a retry. Bound retries and recreate
  resources if errors persist.
* After success check clear and then draw separately. Short-circuit the
  sequence on failure. Clear operates on a context and cannot infer which
  program the caller intends to draw. No call rolls back device writes.
  Release or context loss retires pending groups with their program.

This protocol uses string paths and runtime checks. The
[typed host design](typed-graphics-host.md) describes future compiler checks.

### Browser verification

To reproduce from the repository root with the browser prerequisites above,
run the following commands. The [test](../../tests/webgl_host.mjs) builds
the shaders and embeds them in a temporary copy of the
[RBV fixture](../../tests/fixtures/webgl_draw.rbv) before compiling the page.
The fixture contains placeholders and requires this build step.

```sh
cargo build --release --bin brievc
BRIEV_HOME="$PWD" node tests/webgl_host.mjs target/release/brievc
```

### Depth and canvas dimensions

Call `gl_depth(ctx, true)` to enable the default less-than depth test.
The default is disabled. A missing depth buffer returns false when enabling.
`gl_clear` clears both colour and depth, including between successive frames.
After context restoration configure depth again.

Give the canvas an explicit CSS size independent of its pixel dimensions.
At startup and on resize, call `gl_fit(ctx, maxEdge)` with a positive pixel
limit. It uses client width and height, device pixel ratio and the smaller
of the requested cap and the maximum renderbuffer size. Empty boxes fail.
Only changed dimensions are written. Resizing discards the frame, so redraw
with the actual drawing buffer ratio from `gl_aspect(ctx)` (zero on error).
The next draw resets the viewport. The [browser checks](../../tests/webgl_host.mjs)
exercise portrait, landscape, draw order and depth clearing.

## Reading the interface

In [surface](../../examples/gpu/graphics/surface.abv), the draw binds one
nested struct per vertex. A helper attaches centroid sampling to the normal
and transfers the whole surface. The fragment reads the normal and material
tint. The unused integer never consumes an attribute or varying slot.
Names such as `payload.material.tint` trace the transfer back to the field.

- Plain nested structs support typed parameters, literals, helper returns and
  field access. All leaves of an input share the parameter's binding rate.
  Split inputs into separate parameters to supply different rates. Apply
  interpolation requests to individual leaves. The inspector limits record
  nesting to 32 levels, expanded records to 1024 fields and plans to 16384 steps.
- Attribute locations follow declaration order among live inputs. A matrix
  reserves consecutive locations for its columns. Divisor 0 advances per
  vertex and divisor 1 per instance. The host must provide matching columns.
- A uniform lists the stages that consume it. Trace dependencies back from
  the fragment output, switching to vertex use for raster operands. A shared
  parameter can appear in both stages. Uniform indices are logical keys.
- Each live transfer has one typed link shared by the vertex producer and
  fragment reader. Record transfers visit fields in lexical order. The
  varying number identifies this link independently of API location choices.

The default `--target logical` preserves target-independent requirements.
`--target webgl2` checks a conservative ES 3.00 interface with at most
16 attribute locations and 15 unpacked varying slots. It supports perspective
and centroid sampling. It rejects screen-linear transfer, flat transfer
requiring first-vertex remapping, unprojected `Int` values and one-dimensional
vector or matrix axes. No approximation or partial report is produced.
These are limits of the current projection. Device-specific uniform budgets,
actual linking and pixel correctness still need browser validation.

## What the programmer decides

A mesh carries a colour at each vertex. A framebuffer needs a colour at
each covered location. The programmer specifies how one becomes the other.
The compiler generates the shader entry points and the interface between them.

The first function below is inspectable. The later record and host examples
are design sketches for the remaining stages.

```briev
import { Vector } from "std/types/tensor.bv";
import { raster } from "std/graphics.bv";

defn paint(clip: Vector<Float32, 4>, tint: Vector<Float32, 4>) {
    term raster(clip, tint);
};
```

For a triangle, bind three clip positions and three colours as vertex
streams. Bind the result to a colour attachment. The vertex entry writes
position and tint. The rasteriser assembles and clips the triangle, determines
coverage and interpolates tint. The fragment entry returns that colour.
There is no scalar call that could calculate that result from one vertex.

Change only the tint binding to a draw parameter. The same source now
describes a constant colour across the triangle. A backend can read it
directly in the fragment entry if precision and observable behaviour agree.
The position still determines coverage. Removing the last interpolant must
never remove the draw's geometry.

A possible host call is `draw(mesh, shade, camera, model)`. Its typed
contract supplies topology, stream rates, resources and output attachments.
Each binding carries its rate even when camera and model have identical
types. A future `env` (§7.6) could supply shared inputs. The first draw
requires no such extension. A library projection helper can accept a vertex
and camera and expand to the same explicit clip and payload operation.

## The question the compiler cannot answer

Consider diffuse lighting with a unit light direction. Both expressions
are useful and all their arithmetic is pure.

```text
Gouraud   raster(clip, max(dot(normalize(n), light), 0.0))
Phong     max(dot(normalize(raster(clip, n)), light), 0.0)
```

Take two endpoints with equal clip w, normals (1,0,0) and (0,1,0), and
light (1,0,0). At the midpoint the first gives 0.5. The second normalises
(0.5,0.5,0) and gives approximately 0.7071. Moving normalisation across
the boundary would visibly change the image. Even a perfectly inferred
stage for every operation cannot recover a missing artistic decision.

A multi-field example uses illustrative aliases for vectors and matrices.
The record fields describe a surface independently of any target's slots.

```text
struct Surface { normal: Vec3, colour: Vec4, uv: Vec2, materialId: Int }

defn shade(position: Vec4, transform: Mat4, s: Surface, light: Vec3) {
    let clip = transform * position;
    let f = raster(clip, Surface {
        normal: s.normal, colour: s.colour, uv: s.uv,
        materialId: flat(s.materialId)
    });
    term illuminate(f.colour, normalize(f.normal), light, f.materialId);
};
```

Here the transform is per instance and light is shared by the draw.
The normal and colour use perspective interpolation. The material comes
from the first logical vertex, even if a backend reorders indices. The
integer default already requests flat transfer. Spelling it out documents
intent. The unused UV can disappear if its production is unobservable.
If a later material reads UV, derive the additional interface automatically.

Use `linear(v)` for a screen-space ramp, `perspective(v)` for perspective
correction and `centroid(perspective(v))` to constrain sampling near an edge.
Preserve requests through helper calls and record construction. A target
may choose among permitted centroid locations. Exact cross-device agreement
on the sample point is outside this guarantee.

## How this fits Briev

- Ordinary `defn` helpers express value dependencies. Instantiate a shared
  helper at each legal use. Keep `node` and `txn` responsible for changes
  over time, including submission and resource updates.
- Use `struct` for payloads and existing `type` and `op` mechanisms for
  mathematical abstractions. Resolve the standard transfer primitive by
  identity. Renaming a helper or aliasing the import leaves its meaning intact.
- Keep `attr` (§8.9) descriptive and `spec` concerned with physical
  representation. Neither may secretly change how often code executes.
- A stage annotation on every function would force shared helpers to choose
  prematurely. A special position type alone would leave the interpolation
  choice unresolved. Admit an explicit placement escape only after a concrete
  counterexample survives D31 review. Compute pipeline depth `stage<N>` and
  historical tensor fragment shapes carry no graphics meaning.

## One analysis for all targets

1. **Bind the invocation.** Begin at the selected draw or dispatch. Retain
   source spans and binding provenance for every input and required output.
   Represent constant, scene, frame, draw, instance, vertex, primitive,
   fragment and sample frequencies. Compute work items and groups form a
   separate execution context. These relationships form a graph. A vertex
   can be shared by multiple primitives.
2. **Collect constraints.** Track variability separately from permitted
   execution domains. A derivative of a draw constant can still require
   fragment execution. Propagate operation requirements through calls and
   control flow. Check uniform control where required. A compute workgroup
   barrier cannot be satisfied by a graphics entry on the initial profiles.
3. **Resolve transfers.** Trace required outputs backwards and available
   producers forwards. Unify compatible crossings for one clip position,
   checking every path. Preserve the logical primitive order. Reject
   incompatible clip positions, circular dependencies and missing transfers.
4. **Build the interface.** Flatten live fields with stable logical paths,
   scalar kinds, precision, interpolation and sampling. Pack only compatible
   fields within target limits. Assign physical locations and resource
   bindings once for both sides. Retain a map back to source fields.
5. **Choose a legal implementation.** Lift invariant arithmetic or specialise
   helpers only with evidence for §9.9.4 equivalence. Preserve precision,
   failures, resource reads and observable evaluation counts. Never assume
   reassociation is harmless. Reject a missing capability if no equivalent
   implementation exists.
6. **Project and check.** Emit entry points and host binding metadata from
   that plan. Validate the generated pair together. Translate target errors
   through the source map. Keep target syntax out of the frontend contract.

## Diagnostics and inspection

The graphics checker distinguishes an unbound definition check from a
logical draw and a WebGL2 draw. A successful logical plan can still fail
when a target lacks a required interpolation rule. The [CLI tests](../../tests/graphics_plan.rs)
exercise both early evaluation errors and late checks on live transfers.

For example, replacing the arithmetic in `wrapped` in the
[lighting helper](../../examples/geometry/lighting.bv) with a direct call
to `Sqrt#` gives this WebGL2 diagnostic (paths abbreviated).

```text
webgl2 draw shade: intrinsic Sqrt# has no graphics binding. Use a supported graphics wrapper. For draw-wide values, compute on the host and bind the result.
  call path: shade -> illumination (lighting.bv) -> wrapped
```

Read the last frame first. A renamed import shows both the alias and the
exported name. A missing function may need a selective import in the
calling file. A missing graphics intrinsic needs a supported implementation.
The cosine in this example varies per fragment, so replacing it with a draw
constant would change the lighting. Keep the fragment-dependent arithmetic
in the shader. For host contracts, preserve the check before binding any
draw-wide result.

The evaluator shares an immutable call path among steps in each frame.
WebGL2 validates the live steps after evaluation and can still name the
helper that produced a rejected transfer. This metadata stays in the compiler.
Import resolution errors can occur before any call path exists.

A missing transfer deserves a different diagnostic from an impossible
one. Proposed diagnostic wording for a vertex normal used directly by
fragment lighting follows. The code is illustrative.

```text
G042  vertex input n reaches fragment colour without a transfer
      producer  mesh.normal → n
      consumer  colour attachment ← diffuse(n, light)
      interpolate lighting   raster(clip, diffuse(n, light))
      interpolate normals    diffuse(raster(clip, n), light)
```

Show both rewrites when both are legal. For a derivative needed by clip
position, trace the call chain to the fragment requirement and the vertex
consumer. No choice of interpolation can send that value backwards.
For unsupported interpolation name the target, field and exact requirement.

A future expanded `brievc explain graphics` report for a bound draw
would expose decisions even on failure. For example, with the surface
above and a profile supporting first-vertex selection, show the following.

```text
vertex     position, instance transform → clip
transfer   normal, colour    perspective / centre
transfer   materialId        flat / first logical vertex
omitted    uv                no live consumer, pure producer
fragment   normalise → illuminate → colour attachment 0
resources  vertex streams, instance transform, draw light
retained   normalise after transfer    nonlinear, no equivalence proof
```

## Delivery and falsification

| Step | Evidence required before advancing |
|---|---|
| Frontend | Rename every identifier, alias the import and shadow its name. Rebind tint per draw. Check shared helpers on both sides, nested records, unused fields, conflicting positions, missing transfers and backwards dependencies. |
| WebGL2 first | Emit GLSL ES 3.00 and linked host metadata. Compile and link in a browser. Render a triangle, independently change position and colour in source, and read back interior and exterior pixels. Reject compute dispatch. |
| Semantics | Test the lighting midpoint, unequal clip w, flat integer IDs with distinct values and reordered indices, centroid edges, precision limits, divergent derivative control, illegal barriers and mismatched generated interfaces. Check rejection paths as well as successful draws. |
| WebGPU | Project the same plan to WGSL. Verify matching interpolation on both sides and explicit first-vertex semantics. Compare fixtures within declared precision and sampling guarantees. |
| Native graphics | Generate Vulkan SPIR-V graphics entries and validate the same draws. Preserve native compute regressions on Vulkan and CUDA. PTX compute support implies no graphics target. |

WebGL2 lacks a general native screen-linear qualifier. Require a proven
equivalent lowering or reject that request. Likewise a backend using a
different provoking vertex must preserve the logical selection or report
the limitation. WGSL's flat selection allowing either endpoint cannot
implement a guarantee of the first vertex without additional evidence.

Reopen the design if two intended images cannot be distinguished by the
bindings, operations and transfers, or a valid portable draw forces authors
to duplicate a pure helper solely to name stages. Preserve the smallest
counterexample with its expected pixels and inferred plan.

## Prior art

[Spire's example](https://github.com/csyonghe/Spire/blob/master/Examples/hello/hello.spire)
and [variant analysis](https://github.com/csyonghe/Spire/blob/master/Source/SpireCore/VariantIR.cpp)
show dependency traversal across explicit transfers.
[Slang capability inference](https://github.com/shader-slang/slang/blob/master/docs/user-guide/05-capabilities.md#inference-of-capability-requirements)
illustrates transitive restrictions on reusable functions.
[WGSL interpolation](https://www.w3.org/TR/WGSL/#interpolation) and
[GLSL variable rules](https://github.com/KhronosGroup/GLSL/blob/main/chapters/variables.adoc)
motivate explicit checks of interpolation and provoking-vertex conventions.

## Lighting conformance

Run from the repository root with a release compiler, native linker,
browser WASM toolchain and Playwright Chromium. These modes also require
WebGL2 renderer identification and `EXT_color_buffer_float`.

```sh
node tests/graphics_webgl.mjs target/release/brievc software
node tests/graphics_webgl.mjs target/release/brievc hardware
```

Both modes run the native executable, check the offline browser page for
WASM success and sample the generated draw into an RGBA32F framebuffer.
See the [reference values](intrinsic-compatibility.md#lighting-conformance).
Software mode requires SwiftShader. Hardware mode requests ANGLE Vulkan
and fails on software fallback or an unrecognised renderer. Record the
printed device name alongside the results. Omitting the mode retains the
original SwiftShader draw checks without the additional host requirements.

## Decision reference

The two renderer modes above compare a [native decision](../../tests/fixtures/graphics/decision.bv)
using match and a guarded power calculation with a [straight-line control](../../tests/fixtures/graphics/decision.abv)
and a [branching draw](../../tests/fixtures/graphics/choices.abv). At −1 both
guards in the draw match. Taking the second would return white instead of black.
The control computes the eighth power of the positive part of a dot product.
They agree at the sampled inputs only. Neither arm skipping nor the cost of
a future shader branch follows from this comparison.

Use the fixed triangle, unit clip w, a 16 by 16 viewport and no multisampling.
At row 8, columns 7 and 8 sample signed coordinates −1 and +1. Uniform
weights select constant negative, constant positive, x and −x in turn.
Require exact red bytes (0,0), (255,255), (0,255) and (255,0). Replacing
the third pair with a separate inverted draw must fail that comparison.
The harness logs compiler and fixture hashes, renderer, browser and five
synchronous draw durations including linking and readback. The input is
deterministic with no clock or random seed. These durations establish
execution coverage only. Keep the existing default draw mode usable
without a native linker.

### Float32 branch boundaries

The same software and hardware commands exercise the
[edge draw](../../tests/fixtures/graphics/edges.abv) with WebGL2 optimisation
off and on. They compare both images with each other and the expected pixels.
The compiler path in the commands selects the executable to test.

Each draw reads the red component of all 256 pixels, including uncovered
pixels and those nearest the triangle edges. Two placements of the scalar
coordinate put the decision boundary between sample centres and directly
on a centre. Six uniform inputs cover −1, both signed zeros, 1 and its
immediate Float32 neighbours. The oracle computes coverage from pixel
centres and checks each result within 2e−6 absolute error. This tests that
both zeros select the equality arm. It makes no claim about preserving a
zero sign bit through arithmetic. An independently compiled change from
`<` to `<=` must produce the altered image and fail the original comparison.

The [emission test](../../tests/graphics_plan.rs) separately checks that
the selector multiplication occurs once and that the division stays in
the fallback. Its denominator would vanish at a covered sample where the
other arm is selected. Driver execution cost remains unmeasured.

### Folding proven choices

WebGL2 builds and inspections default to `--graphics-opt on`. Use
`--graphics-opt off` to reproduce the conservative G4 lowering. This
switch controls Briev's optional graphics pass only. The driver can still
optimise either shader. Logical inspection remains target independent.

```sh
for mode in off on; do
  target/release/brievc explain graphics tests/fixtures/graphics/fold.abv --entry shade --vertex clip,coordinate --target webgl2 --graphics-opt "$mode"
done
```

The [fixture](../../tests/fixtures/graphics/fold.abv) has a pixel-dependent
choice and two calls to the same helper with different known flags.
The planner validates both arms and the original live WebGL interface
before specialising. It propagates Boolean literals through selected
joins, compares known Booleans and directly compares finite Float32
literals that are normal or zero. It declines subnormal operands, host
arithmetic and unknown inputs. A known result retains its join ID and
uses only the selected arm. The report names the original predicate ID
for comparison with the reference plan, even when its evaluation disappears.

A backwards walk retains shared producers, the original inputs and all
previously live raster links, including clip dependencies. The emitted
binding layout and stage assignments remain stable. Source maps describe
the actual emitted lines. Unknown choices keep both regions. The browser
test compares both versions against an independent image at two offsets.
Fewer emitted branches alone establish no GPU speedup.

### Reusing a prior result

After folding, the WebGL2 planner visits live expressions in emission
order. It can reuse a binary operation or pure math call when the same
operation, result shape, shader stages and ordered operands are already
available. Float32 literals compare by stored bits. Other computed operands
use definition IDs, following earlier reuse decisions. No operands are
reordered. Raster transfers and joins retain distinct identities.

Each arm sees the earlier definitions in its enclosing scopes. Leaving an
arm removes its private definitions from consideration, including after a
folded choice. Reuse emits a typed copy at the original step so source
maps and the draw interface retain their IDs. The pass never hoists work.

```sh
target/release/brievc explain graphics tests/fixtures/graphics/reuse.abv --entry shade --vertex clip,coordinate --target webgl2 --graphics-opt on
```

In this [example](../../tests/fixtures/graphics/reuse.abv), both arms
can read the earlier `scaled(x)`. Each still computes its own `x * 0.5`.
The report identifies the reused definition and stage. With
`--graphics-opt off`, the fragment shader contains eight multiplications.
With reuse enabled it contains four. The browser harness checks both
images at two offsets against each other and an independent formula.
These counts describe generated GLSL. Actual driver execution time
requires a separate measurement.

## Structured decisions

Inspect the branching draw with

```sh
target/debug/brievc explain graphics tests/fixtures/graphics/choices.abv --entry shade --vertex clip,axis --draw weights --target webgl2
```

A returning `when` becomes a choice between its block and the rest of the
body. A match evaluates the subject once, binds it locally and tests arms in
order. A failed guard continues to the next arm. See SPEC §9.9.4 for the
accepted patterns. Each join records its predicate, both result IDs, the
two arm boundaries and the enclosing definition's line and column when
available. Value IDs distinguish shadowed bindings. The predicate stays
live even when the arms return constants.

The WebGL writer emits a typed temporary and an `if` with an `else`.
Each arm computes and assigns its own result inside that block. Both arms
are checked before publication. The [plan tests](../../tests/graphics_plan.rs)
cover scope, fall-through, incompatible exits and conditional raster rejection.
The existing integer ABI restriction still applies.

### Reading placement and control

For each live choice, `explain graphics` prints the predicate ID and rate,
the control inherited from enclosing guards, the legal stages and the stages
that actually consume the result. Follow the numbered inputs in the plan
to see which binding or raster crossing imposed a restriction.

- A draw input can feed either stage. A vertex or instance input restricts
  an operation to the vertex stage. A raster result restricts it to the
  fragment stage. Pure operations intersect the stages of their operands
  and active guards. The planner rejects an empty intersection with G042.
- A reverse walk from the colour output determines actual use. A raster
  edge requests its clip and payload in the vertex stage. A shared uniform
  calculation can consequently appear in both shaders.
- A draw-wide predicate inside a fragment-varying branch still executes
  under potentially varying control. The report names the first varying
  predicate. A helper inherits the caller's guards. At the join, the
  enclosing control resumes and the result retains its data dependencies.
  The analysis conservatively treats instance, vertex and fragment tests
  as potentially varying, including tests on flat transfers.

The [binding and nesting tests](../../tests/graphics_plan.rs) exercise
these distinctions. Diagnostics during helper evaluation identify the
enclosing declaration and call path. The current source location refers
to the definition, without a separate range for each arm.

Derivative intrinsics and workgroup barriers remain unsupported in draws,
even under draw-uniform control. Device timing and derivative legality
remain open. A driver can predicate or flatten a choice. Source branching
alone promises no speedup. Scheduling independent work with `async`
supplies no predicate.
