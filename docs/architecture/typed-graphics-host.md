# G7 · Typed graphics interfaces for Briev hosts

**Proposal · 30 December 2026.** Let an application import a shader and
work with its inputs as typed fields. Preserve enough information to reject
a bad camera matrix at the assignment and explain which checks still need
a live graphics device. Start with WebGL2 and an RBV host.

The [current host](graphics-pipeline.md#draw-from-briev) accepts integer
handles, string paths and three separately supplied artifacts. That API
stays available. The [G7 plan](../plans/2026-12-30-091950-typed-graphics-host.md)
follows the [graphics hardening programme](../plans/2026-12-29-133617-graphics-hardening.md).
[SPEC §9.9](../../spec/SPEC.md#99-graphics-evaluation-and-rasterisation-staged)
remains authoritative. The host examples below are **design sketches**.
The examples explore typed operations beyond the current constructor API.

## What the programmer sees

Use the existing [lighting shader](../../examples/gpu/graphics/lighting.abv).
Its body computes `projection * model * position`, transfers the normal
with `raster` and shades the surface. The draw supplies these bindings.

| Field | Element type | Rate | Example supply |
| --- | --- | --- | --- |
| position | Vector<Float32, 4> | Vertex | 36 positions |
| normal | Vector<Float32, 3> | Vertex | 36 normals |
| model | Matrix<Float32, 4, 4> | Instance | 900 transforms |
| projection | Matrix<Float32, 4, 4> | Draw | One projection |
| light | Vector<Float32, 3> | Draw | One light direction |

Both matrices have the same shape. Their rates come from the binding,
as required by [D32](gpu-syntax-decision-record.md#d32--infer-graphics-stages-from-bindings-and-rasterisation).
An import alone cannot determine those rates. Start with the existing
build bindings. A future host may supply typed streams and draw values
when they disambiguate the choice. Request an explicit binding for any
remaining ambiguity. Do not infer rates from names.

Proposed host code, assuming the draw above and successful program creation.
In this sketch the initial geometry and transforms are uploaded once.
A real application must also handle creation and initial upload failure.

```text
import { shade } from "./lighting.abv";

let scene = canvas.program(shade);
scene.position = positions;
scene.normal = normals;
scene.model = transforms;
```

A frame stages the changing values. Assignment captures the value at that
point. The host can reuse the same staging storage for the next field.

```text
txn render() [ready && dirty][true] {
    scene.projection = projection;
    scene.light = sunlight;

    match scene.draw(36, 900) {
        Ok(_) => { dirty = false; },
        Err(error) => { message = error.message; },
    };
};
```

The example shows the acknowledgement boundary. A real failure handler
must also suspend automatic retries on persistent errors. An explicit
`scene.prepare()` value with a consuming `submit()` is an alternative if
mutable program fields cannot express ownership or prevent two pending
frames from interfering. Resolve that question before freezing the API.
Keep ordinary functions, field access, imports and `match` wherever possible.

For the Hall of Stars the same pattern would give `canvas.program(hall)`
a `camera` field. Assigning a four-lane vector should highlight the host
assignment, show the expected 4×4 Float32 matrix and link to the parameter
in `hall.abv`. Completion and diagnostics should share the same descriptor.
With the lighting example, `draw(36, 901)` exceeds the 900 transforms.
Reject this statically when capacity is known. A dynamic count retains
the comparison unless a proof covers every path reaching that draw.

## One interface across execution domains

The [graphics frontend](../../src/graphics/mod.rs) resolves a function,
input rates and required outputs. Generate the host descriptor and target
artifacts from that same resolved draw. Key the descriptor by the chosen
entry, binding layout, topology, target capabilities and ABI version.
Keep the shader sources, manifest and generated host interface together
through packaging. Invalidate dependent builds on imported helper, layout,
target or ABI changes. Reject mismatched bundles even when shapes coincide.

The public interface describes typed values and streams. Locations,
WebGL handles and upload functions stay in the backend. A WebGPU or native
adapter must specify its own completion and failure model. Require an
explicit capability diagnostic for unsupported semantics. No additional
backend is qualified by this proposal.

| Boundary | Establish here | Recheck when |
| --- | --- | --- |
| Host compilation | Field identity, type, shape, rate, statically known bounds and definite initialisation on all paths | The resolved draw or relevant program facts change |
| Program creation | Actual active inputs, layout, locations, ownership and device availability | Relink, release, context loss or restoration |
| Frame preparation | Live handles, dynamic sizes and counts, valid conversions, required inputs and immutable snapshots | Any pending value or resource changes |
| Submission | Upload outcome, clear outcome, draw outcome and context health | Every submission |

Drivers can remove unused inputs. Reconcile reflection with the descriptor
once per linked program. Never silently omit a required active input.
Only successfully initialised, still-valid bindings may be reused. A
plain integer from foreign code cannot establish resource identity.
Keep the checked dynamic path for strings and hand-supplied shaders.

## First implementation contract

[G7.0 and G7.1](../plans/2026-12-30-095510-checked-uniforms.md) stage the contract
in SPEC §9.9.5 and implement [dynamic WebGL2 groups](graphics-pipeline.md#checked-uniform-groups).
The caller explicitly sequences upload, clear and draw and captures the log.
[G7.2](../plans/2026-12-30-124609-graphics-host-descriptor.md) adds the
[typed descriptor and bundle check](graphics-pipeline.md#typed-host-descriptor).
[G7.3](../plans/2026-12-30-131819-rbv-graphics-import.md) implements
[direct imports](graphics-pipeline.md#import-a-draw-into-an-rbv-page) as
program constructors. Typed assignments and a combined submission result
remain future work.

Start with changing uniforms on an already linked program and resident
geometry. Leave allocation, resize, attribute replacement, release, foreign
calls and context changes outside the group. Use one exclusive context.

1. **Prepare.** Snapshot each field into independent storage. In the Hall,
   wind, cue and star pose can all reuse one four-float buffer. Saving
   three references would upload the last value three times. Validate
   the complete group before issuing GPU commands. Reject invalid input
   without clearing or drawing.
2. **Upload.** Apply all pending uniforms and check the group before clear.
   Only success publishes the new binding state. If any upload fails,
   preserve the first diagnostic, invalidate the affected group and require
   a complete rebind before reuse. Earlier writes may already be visible.
   Report the failing phase and identify a field only when known.
3. **Clear and draw.** Check clear before issuing draw. Check draw before
   reporting success. Keep context loss detection independent of the error
   flag. Invalidate children and recreate resources after restoration.
   If error flags cannot be cleared reliably, retire the affected session.
4. **Acknowledge.** The application may conservatively publish its camera
   cache and retire the pending cue only on success. Keep redraw pending
   on failure. Allow bounded retry even when animation is idle. A successful
   upload followed by failed clear or draw does not undo that upload.
   A failed draw can leave a cleared framebuffer.

The result reports the checked submission outcome. GPU completion and
presentation are separate events. Briev transaction rollback cannot undo
browser effects. Expose one result to a caller that explicitly chose a
group. Preserve each immediate Boolean, short-circuit path and `gl_log()`
observation in the [existing library](../../lib/std/web/webgl.bv). A future
optimiser must demonstrate equivalent observable behaviour before moving
a check past a state write, diagnostic read, external effect or failure
branch. Otherwise retain the check and explain the unresolved obligation.

## Why these boundaries matter

The [browser host](../../lib/glue/web/webgl.js) clears a binding's count
before upload and publishes it after checking for errors. In an isolated
Hall replay, a test wrapper supplied 15 floats to the camera matrix upload
after host validation. This deliberately induced a device API error.
The control used 16 floats. Chromium with ANGLE Vulkan on an RTX 3060
and SwiftShader agreed on the following outcomes.

| Check placement | Failed frame | Next stationary frame |
| --- | --- | --- |
| Immediate | Stopped before clear | Retried and changed the camera uniform |
| After draw only | Issued clear and draw | Kept the old matrix |
| After the last uniform, unchanged caller | Stopped before clear | Kept the old matrix because the caller already recorded success |

Polling earlier is insufficient if the host acknowledges individual writes
too soon. Independently, injecting a failed cue reset after cancelling a
MOV Light preview left the Hall treating the cue as cleared. A later draw
reported insufficient cue data. Track this as a separate application
recovery test, including reduced motion. Neither injected fault establishes
a cause of phone latency.

The Hall study at game revision `1377954` used the unchanged offline page.
Three 144-frame sweeps per setting used Chromium build 1194 with GPU
compositing, fixed buffers and no GPU timer queries. A wrapper modelled
three polls instead of five during successful yaw frames.

| Median render callback | Immediate | Three polls |
| --- | ---: | ---: |
| Balanced, 665 × 1440 | 1.2 ms | 0.9 ms |
| Sharp, 887 × 1920 | 1.3 ms | 1.0 ms |

Neither schedule produced an interval above 25 ms. The Sharp control
tail varied sharply across runs. The wrapper omitted typed staging and
recovery. Treat 0.3 ms as a measured opportunity on this setup. No phone
or presentation improvement has been established. Verify GPU compositing
separately from WebGL acceleration. Software readback distorted earlier
frame measurements.

[OpenGL ES §2.5](https://registry.khronos.org/OpenGL/specs/es/3.0/es_spec_3.0.pdf)
allows multiple error flags with unspecified order. The
[WebGL context loss rules](https://registry.khronos.org/webgl/specs/latest/1.0/)
explain why a later clean error flag cannot prove liveness.
[Chromium's GetGLError](https://chromium.googlesource.com/chromium/src/+/main/gpu/command_buffer/client/gles2_implementation.cc)
can wait for the command buffer. [regl](https://github.com/regl-project/regl/blob/gh-pages/lib/core.js)
illustrates separating static inputs from dynamic uploads.
[WebGPU error scopes](https://www.w3.org/TR/webgpu/#dom-gpudevice-pusherrorscope)
illustrate grouped observation with asynchronous results. These are
design references inspected on 30 December 2026.

## Implementation and acceptance

G7.4 onward is proposed. Keep the immediate API as the comparison and
rollback path throughout.

| Stage | Deliverable | Evidence required to advance |
| --- | --- | --- |
| G7.0 | Review the SPEC §9.9 contract, ownership, rates, retry and result semantics | Trace success, partial failure, cancellation and restoration. Resolve staging lifetime and syntax under D31. |
| G7.1 | Prototype an explicit uniform group in the library using a test descriptor | Extend [host tests](../../tests/webgl_host.mjs) with aliased buffers, every failing slot, failed clear and draw, context loss, stale handles and stationary retry. Assert operation order and legacy logs. |
| G7.2 | Derive the typed host descriptor from the graphics plan | Deterministic output, matrix layout, source references, inactive inputs and rejected stale bundles. |
| G7.3 | Resolve direct ABV imports from RBV | Package a complete offline draw. Exercise imported helper edits, cycles, duplicate entries and ambiguous rates. |
| G7.4 | Check binding and stream obligations | Reject wrong type, missing first binding on one path and 901 instances from 900 records. Accept 900 and guard unknown counts. |
| G7.5 | Remove only proven redundant checks | Compare checked and optimised traces, diagnostics and pixels. Show discharged and residual obligations in graphics inspection. |
| G7.6 | Trial the Hall migration | Compare camera, sound, cue expiry, recovery and images against the immediate host. Measure fixed-buffer desktop and physical phone pacing before making a speed claim. |
| G7.7 | Exercise a second graphics backend | Reuse the same host interface, verify target-specific errors and completion, and reject unsupported capabilities explicitly. |

The smallest next experiment is a three-uniform group with a single
acknowledgement. Fail the middle upload, keep the camera stationary and
require a successful full retry before the next draw. This can test the
contract before any parser or import changes.
