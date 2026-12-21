---
schema: "codex-work-plan/v1"
created_at: "2026-12-21T18:56:49+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "0569a3d2f8b2211fcae4fa7accbf0b371a959486"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-21-171829-batch-three-checked-lowering.md", "docs/plans/2026-12-21-085316-compiler-correctness-by-stage.md"]
---

# Rubedo inference on the Briev compiler roadmap

## Purpose

Use Rubedo to detect Briev correctness and performance regressions in real inference.

## Approach and alternatives

Establish a repeatable application benchmark, then use measured bottlenecks to drive general compiler changes.

- Keep model-dependent runs separate from quick checks so missing hardware cannot silently pass and routine compilation stays fast.

## Scope and documentation

Update the active plan index and benchmark strategy. Preserve existing rationale and source comments. No code, language, toolchain pin or device policy changes in this planning step.

## Verification

- Check local document links, reconcile recorded times and outputs with the saved runs, and inspect the staged diff.

## Results and evidence

### Starting point, 21 December 2026

Briev `0569a3d2f` built Rubedo `50d7cb376` using the release compiler
identified in the [complete 42-row C suite and bridge comparison](../../benchmarks/results/2026-12-21-checked-lowering.md).
The local compiler overrode Rubedo's older `6093150bd` pin. The Q18 fixture
used Qwen3.8-27B-GSQ-RCO-BuffedMod-IQ3_S_XL-mtp-Q6K.gguf, the default
17-token prompt, greedy sampling, four workers and an RTX 3060 for the
mixed path. The first pair ran CPU first. The second reversed order and
enabled `Q16_TIMING=1` on both sides.

| Q18 measure | CPU | Mixed CUDA |
|---|---:|---:|
| First pair, process wall seconds | 95.356 | 101.767 |
| Second pair, process wall seconds | 93.724 | 104.141 |
| Second pair, internal start to first token, seconds | 37.662 | 48.069 |
| Second pair, eight subsequent tokens per second | 0.1438 | 0.1442 |

Both CPU runs matched the golden after excluding timing lines. Both mixed
runs matched all nine tokens, reply and EOF. All 225 projection sums were
finite. The maximum absolute difference in printed sums was 0.0117.
Each CUDA run logged 1,640 synchronizations. The internal timer starts
after setup. The 10.407 s first-token gap makes prefill the first profiling
target. The counts alone cannot attribute the delay to synchronization.
These two pairs establish a starting observation, with no speedup claim.

Separately, the Escha K=2 block-zero QKV test on Kintsugi-27B-12G matched
10,240 finite FP32 partials bit for bit on each of CUDA and Vulkan against
the independent GGUF table decoder. This covers one projection before
transforms. Full-model Escha parity remains open. Kintsugi's 34.14 tokens/s
is a directional goal until model, format and workload are matched.

## Delivery order and acceptance

1. **Make the comparison repeatable.** Add a runner that takes an explicit
   Rubedo checkout, compiler and local model. Record source revisions,
   compiler and model digests, driver, device, memory, worker count, prompt
   token IDs, sampling settings, backend selection and cold or warm state.
   Reproduce Rubedo's `tools/check_q18_gpu.py` and the separate
   `tools/escha_oracle.py --check-part` check. Report missing models or
   devices as unavailable. Fail a requested device run on CPU fallback.
   Keep model weights outside Briev. Publish the exact invocation and
   measurement schema with the runner.
2. **Expand the oracle.** Keep the golden and add short, long, batch-boundary
   and multi-turn prompts. Compare per-step logits at identical token
   histories against a pinned reference. Set absolute and relative tolerances
   per format from independent reference measurements before evaluating a
   candidate. Check finite values, greedy token IDs, termination and output
   lengths. Demonstrate rejection of a NaN, a perturbed logit with unchanged
   argmax, a missing token, a flipped Escha bit and an empty run.
3. **Profile in parallel with oracle work.** Separate model loading, prefill,
   first-token work and subsequent decode. Measure host staging, transfer
   bytes by direction, kernel time, wait duration and overlap. On CPU,
   rank hot loops by samples and inspect vectorization remarks, optimized
   IR and linked instructions. Prioritize measured time over warning counts.

Once the runner and expanded oracle pass, dispatch independent experiments
against the same frozen revision. Each must include an unrelated Briev
fixture exercising the same rule.

| Compiler work | Evidence required before changing defaults |
|---|---|
| HIR effects and GPU residency | Track binding identity, aliases, byte ranges, writes and observations through joins. Compare repeated device reads with intervening host reads, writes and escapes. Keep required synchronization and transfers. Reject if a stale read passes or verified savings do not reduce wall time. |
| CPU vectorization | Isolate one measured blocker in actual generated IR. Compare disjoint and overlapping inputs, tails and strict floating-point behavior. Reject changed results, absent vector instructions or no reproducible gain. |
| Device memory layout | Derive access strides from checked indexing and target properties. Compare transactions and end-to-end cost including repacking. Honor pinned layout, ABI and frame observations. Verify real geometry on device, including tails and out-of-range controls. Reject a local kernel win that slows inference. |

### Graduation

Keep CPU as the reference default. Before promoting a change, repeat
alternating parent and candidate runs with identical instrumentation,
hardware, model and prompts. Report sample counts, median and spread for
first token and decode separately. Require same-run correctness, a gain
larger than measured variability and investigation of every regression.
Record all C suite rows before and after each optimization, run the full
compiler gate and preserve device evidence for each affected backend.
Update the [benchmark strategy](../architecture/benchmark-strategy.md),
HIR fact contracts and lowering rationale with the implementation.
No compiler dispatch may depend on Rubedo identifiers, model names or
algorithm recognition. Refresh the downstream pin only after qualification.

## Change history

- 2026-12-21T18:56:49+01:00 — Plan created before implementation.
