# Stateful frame processor

The reactor keeps a 16 × 16 background estimate on the device. Each frame
marks pixels whose difference from the old estimate is at least eight.
It then updates the estimate with `floor((3 × background + pixel) / 4)`.
Pixels and the initial state are integers in the range 0 through 255. A
second node counts changed pixels in each 16-pixel tile and exposes 16
counts. The host checks all observed counts and every final background
pixel against its CPU reference.

Build the release compiler with `cargo build --release`. On a machine
with Vulkan, an NVIDIA GPU compatible with `sm_86`, and CUDA Toolkit,
run the device gate from the repository root.

```sh
bash examples/gpu/streaming/verify.sh
```

The gate runs the Briev host with Vulkan and the independent CUDA
Graphs implementation. It expects 31 observations at period one and
four at period ten, including the final partial group. It checks the
actual Briev driver and verifies that an intentionally wrong reference
fails. Build and run logs go to `target/streaming-baseline/` by default.

Both hosts complete each frame before reusing its input buffer.
Observing every ten frames skips 27 summary readbacks. Each frame
still has an upload and a synchronous execution. This gate qualifies
correctness. Timing requires paired runs with instrumentation outside
the measured interval.

The current derived PTX path rejects the indexed tile reduction. Briev
builds the portable SPIR-V path for this application. The independent
CUDA comparator uses two kernels and graph variants with or without a
summary copy. [Streaming strategy](../../../docs/plans/2026-11-30-144935-stateful-gpu-streaming.md)
