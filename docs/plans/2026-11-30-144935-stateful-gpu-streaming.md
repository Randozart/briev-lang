---
schema: "codex-work-plan/v1"
created_at: "2026-11-30T14:49:35+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "a750cc557ca6ef3dda3cf56370bbf211b73bef45"
supersedes: []
superseded_by: []
related: []
---

# A GPU language for stateful, streaming programs

Briev's best opportunity is a program that keeps running. A native `.bv` host supplies a frame or batch. An imported `.abv` reactor owns persistent device state, its guards determine which work fires, and the host reads a result when the application needs one. An author should be able to point to a source operation and understand why the GPU waited, why bytes crossed the bus, or why two stages ran separately.

## What the 3060 tells us

The prepared-reactor experiment ran the same Briev host and two dot stages on one RTX 3060. Across twelve paired rounds and seven reuse counts from one to 1,024, Briev's CUDA backend won every matched first-job and warm-job comparison. At 1,024 executions, the synchronous execute span averaged about 8.0 µs per iteration on CUDA and 16.9 µs on Vulkan. Each execution reused resident inputs. These numbers establish the cost of that workload and observation policy. A changing frame stream and an independently tuned CUDA application are separate experiments. [Measurements, timing boundaries and reproduction](2026-11-30-141432-prepared-reactor-application-crossover.md)

Briev already derives batches, checks when replay is safe, and can fall back to fresh submission when a guard or capacity changes. Standalone accelerator packages can pair a portable node with a matching authored PTX kernel. The current PTX target is `sm_86`, and native host imports require known writes. Keep the portable node as the starting point. Reach for BAD when profiling identifies a kernel worth specializing and the host can account for its effects. [Checked replay](2026-11-30-134118-checked-prepared-replay.md) · [GPU target and host contracts](../guides/running-abv.md)

CUDA Graphs already amortize launch setup, and XLA already fuses GPU operations. The engineering question for Briev is what its reactor contracts let it derive about transfers, synchronization and launches across repeated calls. A useful answer explains a decision in the author's terms, for example “the host reads the event count here” or “the next frame overwrites an input still in use.” [CUDA Graphs](https://docs.nvidia.com/cuda/cuda-programming-guide/04-special-topics/cuda-graphs.html) · [XLA GPU architecture](https://openxla.org/xla/gpu_architecture)

## First application and decision criteria

Build a frame processor that keeps a running background estimate, detects changes, and returns a small event summary. It exercises persistent state, conditional work and a meaningful host observation. Start with a CPU reference that defines initialization, update order, threshold behavior and the summary. Use a deterministic sequence with quiet frames, changes near the threshold and consecutive events. Keep correctness instrumentation outside timed runs.

1. **Change when the host observes.** Run one host loop that reads after every frame and another that reads after ten. Feed identical frames, advance the background estimate on every frame, and compare each observed result with the reference at that boundary. Check the final resident state in both runs so a dropped update cannot hide behind a correct event count. Preserve failure reporting and input-buffer lifetimes. The existing synchronous execute contract matters here. If completion is observable at each call, give deferred execution an explicit boundary before trying to remove that wait.
2. **Account for the time.** Count submissions, transfers, bytes and host waits. Compare first-frame latency, steady-state frames per second and tail latency at the declared observation boundary. Keep queue depth and input arrival policy visible. If observing every ten frames removes waits without improving throughput, profile the remaining cost before adding another scheduling pass. If latency rises beyond the application's needs, keep the per-frame policy available.
3. **Give CUDA a fair comparison.** Write an independent CUDA Graphs version on the same 3060. Allow fusion, persistent buffers and graph reuse on both sides. Match inputs, precision, outputs, observation policy and timing boundaries. Declare the acceptable performance margin before timing, interleave paired runs, and report variation. Record setup separately so that short jobs and long-lived sessions each have an honest result.
4. **Run the portable source on a second vendor.** Use an actual Intel or AMD GPU. Record device, driver, image selected, observation schedule and oracle results. Compare the two observation policies on that device. Hardware coverage extends to the configurations actually exercised. If porting requires changing the reactor, record the precise feature or compiler decision that forced the edit.
5. **Let another programmer change it.** Give them the example and its user documentation. Ask them to add a stage, predict which operation makes the host wait, and diagnose one measured slowdown. Record where they needed compiler internals. That identifies what the guide, diagnostics or execution-plan report must explain.

Use this application to decide what to build next. If kernel execution dominates, investigate the lowering or a measured BAD specialization. If transfers or waits dominate, follow the source dependency that requires each one. If the machine runs it well but the author cannot explain its behavior, improve the explanation before expanding the kernel catalog. Any optimization the example motivates must also work for another reactor with the same proven properties.

## Scope and status

This milestone is proposed. The first deliverables are the portable reactor, two host loops, CPU oracle and matched CUDA comparator. Record device results with the compiler revision and reproducible inputs. Document any new completion or lifetime contract in the accelerator guide alongside its behavioral tests. The existing crossover measurements above are the baseline evidence for choosing this experiment.

## Change history

- 2026-11-30T14:49:35+01:00 — Recorded the strategy, alternative investments and acceptance criteria. Documentation verification covers the staged diff, linked repository records and the quoted measurements.
