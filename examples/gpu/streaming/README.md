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

The gate runs both the synchronous and deferred paths. Deferred Vulkan
queues copies of each new input and executes the queued frames in order
at a summary readback. CUDA Graphs uses a ring of pinned input slots
and waits before reusing a slot. At period ten, the Briev bridge reports
four batch completions and ten total completions, including transfers.
The synchronous implementation reports 31 batch completions and 67
total completions at the same observation cadence. The gate also
injects a submission failure and checks explicit wait and capacity drains.

Set `BRIEV_STREAM_TIMING=1` to print one observation latency in
nanoseconds per line before the final observation count. A sample
starts after the previous observation's validation (or after setup
for the first sample) and ends when the summary is ready. The final
background check and teardown are outside these samples. Keep
`BRIEV_ABV_TRACE_WAITS` unset during timing.

The current derived PTX path rejects the indexed tile reduction. Briev
builds the portable SPIR-V path for this application. The independent
CUDA comparator uses two kernels and graph variants with or without a
summary copy. [Streaming strategy](../../../docs/plans/2026-11-30-144935-stateful-gpu-streaming.md)
