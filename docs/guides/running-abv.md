# Run Accelerated Briev from a shell or a host

An `.abv` file defines the program’s state and guarded nodes. Its generated
host runner evaluates the guards and launches eligible bodies on the GPU.
The examples below use Linux, a C compiler, and a compatible GPU driver.

## Run a program

From the repository root, build the compiler and run the guarded example.

```sh
cargo build --release --bin brievc
./target/release/brievc run tests/fixtures/abv_guarded_dispatch.abv --out target/demo/gpu
```

The left node fires and fills its array with the integers 1 through 32.
The right node’s guard stays false, leaving its array zeroed. Both cases
appear in the final report.

```text
[run]   left[0] = 1 | left[31] = 32
[run]   right[0] = 0 | right[31] = 0
```

Run the linked program again with
`./target/demo/gpu/abv_guarded_dispatch_runner`. For device diagnostics,
prefix the command with `BRIEV_ACCEL_VERBOSE=1`. The runtime chooses a
driver using the available device images and can use `BRIEV_ACCEL_DEVICE`
as a preference.

## Build and link for a subprocess

Use `build` to generate the C runner, device images, header, and runtime
archives. To produce a reusable executable separately from its first run,
link the generated runner once.

```sh
./target/release/brievc build tests/fixtures/abv_guarded_dispatch.abv --out target/demo/gpu-host
./target/release/brievc link target/demo/gpu-host/abv_guarded_dispatch_runner.c
./target/demo/gpu-host/abv_guarded_dispatch_runner
```

The link step uses the staged runtime archives and prints the executable
path. It can run on a build host with a C compiler. A host can launch that
executable as a subprocess and check its exit code.
The console summary is for inspection and shows array endpoints. It
provides no full-array data format.

## Import the reactor from Briev

In a native `.bv` executable, use a module alias for the accelerated
program. The compiler builds and links the GPU runner when it builds the
caller.

```briev
import gpu: "./abv_guarded_dispatch.abv";

let phase: Int = 0;
let input: Int[32];
let left: Int[32];
let right: Int[32];

node calculate [phase == 0][phase == 1] {
    phase = 1;
    foreach k in 0..32 {
        input[k] = 10;
    };
    let status = gpu.run(&input, &left, &right);
    when status != 0 { endprogram status; };
    Print#(left[0]);
    Print#(" ");
    Print#(left[31]);
    endprogram Print#("\n");
};
```

Write the caller beside its [.abv module](../../tests/fixtures/abv_guarded_dispatch.abv)
and run `brievc run caller.bv`. The program prints `11 42`. The disabled
node's array stays zero. You can also run the checked-in
[caller fixture](../../tests/fixtures/abv_native_import.bv), which checks
every element across two calls and prints `101 132` after the second call.

```sh
./target/release/brievc check tests/fixtures/abv_native_import.bv
./target/release/brievc run tests/fixtures/abv_native_import.bv --out target/demo/abv-import
```

Pass the address of each eligible one-dimensional buffer in declaration
order. The projected method requires `Int[N]` for signed 64-bit elements
and `Float32[N]` for 32-bit float elements, with the exact declared
element count. A buffer that's both seeded and written takes one argument
and is updated on success. A call starts from the accelerator's initial
state, stages its inputs, and publishes outputs after successful readback.
Output buffers for distinct arguments must be disjoint. The method returns
zero on success or an error code from the [runtime header](../../lib/runtime/briev_accel_rt.h).
It preserves outputs on failure. Input values must satisfy the source
program's contracts.

The import currently supports one accelerated module per native x86-64
Linux executable. Its calls are synchronous and serialized. Use an ordinary
buffer-backed GPU schedule with known writes.

## Call the reactor from C

After the build above, save this as `target/demo/gpu-host/host.c`.

```c
#include "briev_accel_rt.h"
#include <stdio.h>

int main(void) {
    int64_t input[32], left[32];
    BrievAbvBuffer buffers[] = {
        {"input", BRIEV_ABV_I64, 32, input, NULL},
        {"left", BRIEV_ABV_I64, 32, NULL, left},
    };
    for (int i = 0; i < 32; ++i) input[i] = 10;
    int status = briev_abv_run(buffers, 2);
    if (status != BRIEV_ABV_OK) return status;
    printf("%lld %lld\n", (long long)left[0], (long long)left[31]);
    return 0;
}
```

Compile the runner in library mode and link it with your host.

```sh
(
  cd target/demo/gpu-host
  cc -O2 -DBRIEV_ABV_LIBRARY host.c abv_guarded_dispatch_runner.c \
    libbriev_accel_rt.a libbriev_gpu_rt.a -ldl -lpthread -lm -o host
  ./host
)
```

The example prints `11 42`. A call takes named one-dimensional arrays.
The runtime type matches the accelerated element: `BRIEV_ABV_I64` (`Int`),
`BRIEV_ABV_F32` (`Float32`), `BRIEV_ABV_U8` (`Byte`, from unsigned 8-bit
`UInt8`/`Bit<8>` ports), or `BRIEV_ABV_I8` (`Int8`). Supply the declared
element count exactly; byte ports have no padding. Bind inputs with `input`
and request kernel-written arrays with `output`. One binding can provide
both pointers for an array that is seeded and written. Omitted arguments
keep the program’s initial state or leave the corresponding output private.

Keep the descriptors and buffers valid through the call. Outputs for
distinct bindings must use disjoint memory. A call validates its bindings
before device initialization, then copies the inputs into private state.
It publishes the outputs after the reactor and readbacks succeed. On an
error, caller output buffers retain their prior contents. Status constants
are in the staged [runtime header](../../lib/runtime/briev_accel_rt.h).

Link one generated module and make calls serially. Each call starts from
the program’s initial state and closes its device session at completion.
The first host interface supports schedules with known kernel write sets
and buffer-backed arrays. Image, split, fused schedule and authored PTX
cases return `BRIEV_ABV_UNSUPPORTED` from this entry point. Input values
must satisfy the source program’s contracts.

## Queue work before observing a prepared reactor

A Vulkan prepared session supports `gpu.enqueue(session)`. It queues one
reactor execution using the currently uploaded inputs. After the first
enqueue, subsequent compatible uploads copy the caller's bytes into
the ordered command queue. The caller can immediately reuse its input
array. Each queued execution observes the writes of earlier executions.

An output read completes queued work before publishing its result.
`gpu.wait(session)` completes queued work without a readback.
`gpu.execute(session)` completes queued work and its own execution before
returning, then returns the session to synchronous uploads. Closing a
deferred session drains the queue and releases the session.

Device failures are retained by the session and reported at the
completion boundary. A failed read leaves the caller's array intact.
The bounded queue may complete work early at capacity, a device-dependent
host guard, or an upload that cannot use the inline Vulkan transfer.
CUDA prepared sessions return `BRIEV_ABV_UNSUPPORTED` for enqueue.

Set `BRIEV_ABV_TRACE_WAITS=1` to log completion reasons and command
counts. A count of zero denotes a synchronous transfer. A read names
the output port that needed the completion. The
[streaming example](../../examples/gpu/streaming/README.md) exercises
both observation schedules and failure handling.

For CUDA replay experiments, set `BRIEV_ABV_EAGER_REPLAY=1` to record
an eligible compute batch during prepare. The wait trace reports
recording, replay and discards when guards yield a different batch.
The default still records after observing a repeated batch.

## GPU targets and authored kernels

Derived signed 64-bit PTX kernels support static affine reads from
read-only arrays when both ends of the work-item range fit the array.
Arrays written within the kernel use direct work-item indexing. Signed
arithmetic right shifts accept literal and named constant counts from
0 through 63.

Prepared CUDA dispatches upload the projected scalars loaded by a
qualified signed 64-bit PTX image. The work-item counter comes from
the device index. A scalar read from the device projection still
queues the corresponding host value. Images without emitted scalar
effects use the conservative touched-field table.

A default `.abv` build can package several device images. An authored
`bad<ptx>` unit replaces the matching CUDA kernel. Vulkan uses the
portable Briev node lowered to SPIR-V. A mixed package includes the CUDA
lane only when every scheduled node has a CUDA implementation.

- `brievc build reactor.abv --backend ptx` produces an NVIDIA-only package
  with matching authored PTX overrides. The PTX target currently emits
  `sm_86`.
- `brievc build reactor.abv --backend vulkan` produces a Vulkan-only package
  and skips PTX lowering, including any authored PTX bodies.

Other GPU BAD target markers are rejected. See [GPU BAD units](../architecture/bad-dialect.md#gpu-targets--the-ptx-family-2026-10-01)
for the authored kernel ABI.

## Embed individual kernels

Use the generated runner and [runtime header](../../lib/runtime/briev_accel_rt.h)
for the descriptors, host state layout, and device-specific dispatch
geometry. A native host fills the program’s input fields, initializes the
runtime with `briev_accel_init`, dispatches with the appropriate resident
launch call, reads outputs with `briev_accel_download`, and releases the
runtime with `briev_accel_shutdown`. Use the generated scheduling logic if
your host needs to execute the whole reactor. A direct launch executes the
selected kernel.

The runtime has process-wide state and supports serial calls. Use the
packed descriptors and offsets from the same generated build as the
device images. The [host interface plan](../plans/2026-11-30-080303-abv-host-ergonomics.md)
tracks persistent sessions and Briev imports.

Within a `.bv` program, GPU work can live in an
[`accel` node](../../benchmarks/nbody_newton_accel.bv). The [.abv module projection](../../spec/SPEC.md#72-aliases-and-selective-imports)
runs the imported reactor as a whole.

### Prepare once from native Briev

Import the accelerator under an alias. The compiler generates upload methods for
its input arrays and read methods for its output arrays, with fixed element
types and lengths. The example runs two stdlib row reductions over shared GPU
buffers and reads the final two values. Its native caller is a flat script
with a synthesized one-shot node.

```briev
let session = gpu.prepare();
when session <= 0 { endprogram 1; };
when gpu.upload_data(session, &data) != 0 { endprogram 2; };
when gpu.upload_weights(session, &weights) != 0 { endprogram 3; };
when gpu.execute(session) != 0 { endprogram 4; };
when gpu.read_result(session, &result) != 0 { endprogram 5; };
when gpu.close(session) != 0 { endprogram 7; };
```

A positive session token owns the module until close. Other methods return
zero on success. Use the token on the preparing OS thread. One session can be
active at a time. A second prepare returns a negative status, and calls with
a closed token return invalid binding (1). Recover from a device failure by
closing the session and preparing again.

Uploads copy from caller storage during the call. The first execution uploads
the initial device projection. Later uploads replace only the named input.
Each execution restarts the host scheduler with its initial scalars and
retains device arrays, including weights and prior outputs; a counted kernel
therefore performs its requested work again on every execute. An input
update requires another execution before reading results. Leave multiple
executions between host reads when the program's contract permits it. A
host-side guard that observes an array element completes pending device work
before reading it. Between observations, the runtime groups ordered scalar
updates and dispatches into batches. Repeated executions can reuse a device
recording when an uninterrupted batch has the same commands, scalar values
and dispatch geometry within the session. Updating input arrays can reuse
the recording when those conditions still hold.

To report per-launch wall time, read `ClockMonotonicNs#()` immediately before
and after `gpu.execute(session)`. That measurement is explicit and does not
alter the seeded arrays or the re-armed count. For device time, run with the
runtime's timestamp diagnostics enabled and validate the output at the same
geometry first.

Run the complete example with `brievc run examples/gpu/prepared/host.bv`.
It prints `2048`. [Native caller](../../examples/gpu/prepared/host.bv) ·
[Accelerator module](../../examples/gpu/prepared/reduce.abv)
