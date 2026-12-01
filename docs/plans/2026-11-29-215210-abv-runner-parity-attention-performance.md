---
schema: "codex-work-plan/v1"
created_at: "2026-11-29T21:52:10+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "b9a86cdbf097739a312cf3cabcfb268919ab0969"
supersedes: []
superseded_by: []
related: []
---

# abv-runner-parity-attention-performance

## Purpose

Make Accelerator Briev run the same checked GPU schedule in both entry points and establish a fair attention decode race.

## Approach and alternatives

Keep emitted GPU kernels and dispatch geometry stable. Use the generated host runner as the CLI execution path so there is one implementation of guard evaluation and launch selection. Separate cold host compilation from warm GPU latency.

- A second interpreter for runner guards would preserve the in-process launch path but duplicate host expressions, seeding and synchronization unless a shared schedule representation is introduced.

## Scope and documentation

First slice covers SPIR-V .abv output paths, generated-runner execution and packaged runtime archives, GPU runner docs and guarded-dispatch regression. The measured performance phase targets attention decode and requires a second independent workload before generalizing a compiler optimization.

## Verification

- Check the two-node witness on device, validate Vulkan artifacts, compare both entry points and fresh-output behavior, exercise package layout, and run local code gates. Capture the clean runtime benchmark baseline before performance changes. Compare exact device artifacts and equivalent reference work before claiming speedup.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-11-29T21:52:10+01:00 — Plan created before implementation.

## Performance gate and experiment

Use the RTX 3060 and pin the compiler, driver, kernel geometry, inputs and
floating-point contract. The first case is FP32 grouped-query decode with
20 query heads, 5 KV heads, head width 128 and cache length 4096. Compare
the three-node program with the existing one-node composite and the
checked-in hand-written FP32 flash-decode kernel. Verify all 2,560 results
against the same independent FP64 CPU computation before accepting each
timing. Measure cold initialization separately from a warm step that uploads
Q, runs the schedule and downloads the output. Report p50 and p90 and use
interleaved runs. OpenVINO’s historical device-versus-host numbers answer
different questions and are not the reference for this race.

The full-readback harness moves the CUDA projection even though the caller
observes only the result. Test a temporary driver A/B that copies the exact
output range while keeping the generated kernels, schedule, inputs and readback
result fixed. The hypothesis fails if correctness differs or the interleaved
warm latency does not improve. A positive result is evidence for developing
an ABI-safe range operation, including aliasing and fallback cases.

The local guarded-dispatch regression requires a real device and explicitly
validates the Vulkan target environment. Code validation also includes build,
quick and conformance, Praetor, emitted IR determinism, and the clang matrix.
Keep the full runtime baseline from the clean checkout separate from these
targeted device measurements. Pin matching test artifacts and record any
invalid or incomplete run.

## Qualification evidence, 2026-11-29

The Vulkan regression checked the guarded program in both entry points and
from an unpacked local archive. The two attention strategies' SPIR-V bytes
and generated scheduling code were identical to the clean pre-change
compiler's artifacts, excluding the new CLI array-reporting block. The
generated runner now requires a host C link for CLI use, so cold starts
include that cost.

The CUDA variant of the guarded regression remains red. The same erroneous
array values were reproduced with an observational check in the pre-change
standalone runner. The two counters confirm that the generated guards still
excluded the disabled node. Keep that failure visible alongside the earlier
Vulkan atomic validation failure. The change does not qualify either defect.

See the [decode and row-dot measurements](../../benchmarks/results/2026-11-29-abv-decode-readback.md).
The output-only readback experiment is device evidence for a later runtime
change. The executable in this change retains the existing transfer behavior.
