# Briev GPU streaming research log

This log records what each experiment changed, what the measurement
showed, and what that means for the next experiment. Follow the linked
records for compiler revisions, device configuration, timing windows,
controls, and reproduction artifacts. Append new entries with the date,
hypothesis, controlled comparison, result, and decision. Keep failed
hypotheses visible.

## 2026-11-30

### Batch and replay a reactor

Moving a three-node Vulkan reactor from split submissions to one batch,
with the same final-only readback, reduced small-workload median latency
from **109.1 to 59.5 µs**. The Briev CUDA paths were around **48 µs** on the
same RTX 3060. This showed that submission policy was a substantial cost
and gave us a reason to measure replay, transfers, and device work
separately. [Batching measurements](../../benchmarks/results/2026-11-30-vulkan-reactor-batch.md) · [Replay comparison](../../benchmarks/results/2026-11-30-vulkan-replay-cuda-graph.md)

### Observe a stateful stream less often

The frame processor advances a resident background across 31 changing
frames. With a summary every ten frames, the Vulkan deferred runtime
reduced completion points from **67 to 10** and raised median throughput
from **10,849 to 18,762 frames/s**. Both observation schedules matched all
expected summaries and all 256 final background cells. This qualified
deferred Vulkan execution for the fixture. [Deferred observation experiment](../plans/2026-11-30-151425-deferred-prepared-observation.md)

### Qualify the same reactor on CUDA

Static affine reads and signed right shifts made the portable reactor
eligible for derived PTX. At the ten-frame cadence, synchronous Briev
CUDA reached **45,086 frames/s**, Briev Vulkan reached **13,747**, and the
hand-written CUDA Graphs comparator reached **107,718**. All three used
the same observation policy. We could then investigate the gap on
NVIDIA without changing the Briev source or its oracle. [PTX implementation and comparison](../plans/2026-11-30-170404-ptx-affine-streaming.md)

### Put the transfers in the graph

With identical generated kernels and pinned staging on both sides of
the controlled comparison, capturing frame transfers improved throughput
**1.28×** at the ten-frame cadence. Removing two copied scheduler counters
improved the fused prototype another **1.38×**. The oracle held with
nonzero values in those device slots. The resulting prototype reached
**105,919 frames/s** against **106,022** for the hand-written graph.
The result motivates per-image scalar read effects and graph-owned
staging in the production runtime. [Transfer and scalar-copy experiment](../plans/2026-11-30-173441-cuda-streaming-transfer-graph.md)

### Group work at the observation boundary

One graph per observation reduced both graph launches and host waits
from **31 to 4**, yet slowed both implementations while they executed
the same 62 kernels. Generated throughput fell from **101,097 to
80,697 frames/s**. On this fixture, only the last summary in each group
was consumed. Preserving all 31 background updates and computing only
the four observed summaries reduced kernel launches to **35** and
brought the grouped generated path to **104,156 frames/s**. The
hand-written path given the same pruning reached **108,281**. The
pruned graph improved **1.29×** over the unpruned generated graph in the
paired comparison. Its advantage over synchronous replay was small.
[Grouped graph experiment and traces](../plans/2026-11-30-175225-portable-gpu-observation-graphs.md)

### Derive scalar uploads from the CUDA image

The prepared runner now uses scalar read effects recorded during signed
integer PTX emission. On the RTX 3060, the streaming fixture went from
four commands per CUDA compute batch to two across all 31 frames, with
the same output. A second fixture writes a new scalar value after device
initialization. The compiler adds its upload when the kernel reads that
value, and both CUDA and Vulkan produce the expected result. Authored
BAD images retain conservative uploads. This run counted commands and
checked correctness. [Implementation and reproduction](../plans/2026-11-30-180742-ptx-image-scalar-effects.md)

### Time the scalar-upload change

On the RTX 3060, the prepared CUDA stream rose from **35,815 to 41,412
frames/s** with a readback every frame and from **44,965 to 52,924
frames/s** with a readback every ten frames. Paired speedups were
**1.16×** and **1.18×**, with 24 wins out of 24 at each cadence. The
hand-written CUDA Graphs comparator reached **59,735** and **106,094
frames/s** in the same run. The speedup measures the production
scalar-upload change with the same Briev kernel images.
[Paired timings and method](../plans/2026-11-30-184226-prepared-cuda-scalar-upload-timing.md)

### Prepare and replay a complete frame

With the same generated Briev host and kernel images, preparing the
full frame graph before the loop reached **102,657 frames/s** at the
ten-frame cadence. The current release build reached **55,019** and
the hand-written comparator reached **106,251**. Briev's stream
synchronizations fell from **68 to 34**. Including graph setup, the
31-frame run still took about **0.55 ms**. At the every-frame cadence
the eager split variant had the best throughput. The next design
decision is how to select a replay schedule from the actual port uses
and expected reuse. [Controlled frame replay experiment](../plans/2026-11-30-185120-prepared-cuda-eager-frame-replay.md)

### Derive the CUDA replay candidate in the compiler

The generated runner can pre-record a fixed compute batch and replay
only when the live scheduler emits the same commands. A guard mismatch
falls back to ordinary batching. In the same release-built program,
eager recording improved the 31-frame loop **1.64×** at the ten-frame
cadence and the 310-frame loop **1.06×**. Including session preparation
gave no consistent gain. Eager recording stays an A/B control while
Briev measures the costs of each policy.
[Compiler increment and parity qualification](../plans/2026-11-30-190026-gpu-parity-and-derived-replay.md)

## Open questions

- Can one emitted-kernel effects record safely drive scalar copies,
  graph replay, and observation-based pruning? Opaque images need a
  conservative path. Check actual device scalar reads, host guards,
  persistent state, partial groups, and failure publication.
- Where should each backend choose split or grouped submission?
  Compare both on the same device with equivalent observation rules.
  Track bytes, host waits, kernel counts, end-to-end throughput, and
  tail latency. Fewer calls alone failed to predict the faster schedule.
- Does the approach hold on bandwidth-heavy and compute-heavy
  workloads? The log currently covers NVIDIA hardware. A second-vendor
  claim needs a matched run on an actual Intel or AMD GPU.
- Can the reactor view name the source operation responsible for every
  copy, barrier, and wait? Use the existing wait trace and the same
  effects record that licenses scheduling decisions.

The affine PTX and deferred Vulkan paths are implemented, along with
scalar-copy elision for qualified prepared CUDA images. CUDA transfer
fusion and observation-based pruning remain measured prototypes.
