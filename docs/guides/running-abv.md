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

## Embed the low-level runtime

Use the generated runner and [runtime header](../../lib/runtime/briev_accel_rt.h)
for the descriptors, host state layout, and device-specific dispatch
geometry. A native host fills the program’s input fields, initializes the
runtime with `briev_accel_init`, dispatches with the appropriate resident
launch call, reads outputs with `briev_accel_download`, and releases the
runtime with `briev_accel_shutdown`. Use the generated scheduling logic if
your host needs to execute the whole reactor. A direct launch executes the
selected kernel.

The runtime has process-wide state and supports serial calls. The packed
descriptors and offsets come from the same generated build as the device
images. The [host interface plan](../plans/2026-11-30-080303-abv-host-ergonomics.md)
tracks making that boundary callable through typed buffers.

Within a `.bv` program, GPU work can live in an
[`accel` node](../../benchmarks/nbody_newton_accel.bv). A callable
`.abv` import is a planned [module projection](../../spec/SPEC.md#72-aliases-and-selective-imports).
