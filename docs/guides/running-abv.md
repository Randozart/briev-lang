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

The example prints `11 42`. A call takes named one-dimensional signed
64-bit or Float32 arrays. Use `BRIEV_ABV_I64` or `BRIEV_ABV_F32` and the
declared element count. Bind inputs with `input` and request kernel-written
arrays with `output`. One binding can provide both pointers for an array
that is seeded and written. Omitted arguments keep the program’s initial
state or leave the corresponding output private.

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
[`accel` node](../../benchmarks/nbody_newton_accel.bv). A callable
`.abv` import is a planned [module projection](../../spec/SPEC.md#72-aliases-and-selective-imports).
