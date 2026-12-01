---
schema: "codex-work-plan/v1"
created_at: "2026-11-30T08:03:03+01:00"
timezone: "Europe/Amsterdam"
status: "active"
baseline_commit: "d23ab7b0ae874c3f8c1ecf726b5c9e139a05306f"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-11-29-231052-gpu-correctness-effects-and-performance.md"]
---

# abv-host-ergonomics

## Purpose

Make Accelerator Briev easy to run from a shell and call from a host, with one scheduler and a clear input/output contract.

## Approach and alternatives

First publish and test a short run and build/link example. Then make building a reusable executable a first-class CLI path which reuses the runner linker. Define a generated host interface with explicit named inputs and outputs, typed shape validation, synchronous completion, an owned lifecycle, and structured status. Qualify a single serial instance before considering shared runtimes, concurrent calls or zero-copy. Project that same callable contract through a Briev import alias after the native contract passes.

- Parsing console summaries or exposing a packed projection as the user API binds users to incidental offsets and endpoint-only output. Per-kernel calls hand the schedule back to the user. A source-level import alone would leave lifecycle, errors and buffer visibility underspecified.

## Scope and documentation

README GPU entry, GPU runner guide, future generated host interface and Briev module projection. Current baseline d23ab7b0a emits and links a C main for run, emits artifacts for build, and exposes a process-global single-threaded low-level runtime. Documentation changes land first.

## Verification

- Execute the documented run and build/link commands on Linux, verify both guards and outputs, and check local links. Future tests must call one program twice with different inputs using a single runtime, check every output slot, reject invalid buffers before dispatch, propagate failures without publishing stale output, and verify CUDA/Vulkan and CLI/host parity. Verify a mixed native/GPU project imports and calls a checked surface before documenting that syntax.

## Results and evidence

The [runner guide](../guides/running-abv.md) exercises the checked-in
guarded program through the CLI, the linked executable left by `run`, and
a separately linked host runner.

### Acceptance milestones

1. **Call a reusable executable.** Expose a compiler-managed link step
   with a predictable executable path and an exit status suitable for a
   subprocess. Reuse the link implementation and runtime archives used
   by `run`. Check the linked program on a clean install and keep
   artifact-only builds usable on hosts without a C linker.
2. **Call the whole reactor from a native host.** Have the runner and a
   generated native interface share one scheduler. The host supplies
   named buffers with the declared representation and shape. Validate
   the full call before handing it to the scheduler. Keep working state
   and projected offsets private. Return completion and device or
   contract errors separately from outputs.
3. **Make reuse explicit.** Define what resets between calls and what
   can stay resident. Call twice with different inputs, verify all output
   elements, then verify that a failed call leaves the caller's output
   unchanged. The current runtime has process-wide state, so this gate
   starts with serial calls. Concurrent sessions and borrowed device
   views require lifecycle and aliasing checks before exposure.
4. **Call from Briev.** Project the same checked interface through an
   explicit module alias using the existing import grammar. Validate
   the exported inputs and outputs at the native/GPU boundary before
   documenting example syntax. Exercise the same program from both a
   native host and an importing `.bv` program.

## Change history

- 2026-11-30T08:03:03+01:00 — Plan created before implementation.

- 2026-11-30T08:05:04+01:00 — The initial CLI and manual-link examples passed on the local GPU. Add generated _runner.c as an explicit input to the existing link command. Reuse the link helper from run and keep the foreign-library link command semantics and artifact-only builds. Verify the nested output, subprocess exit and summary, malformed invocations, and the existing foreign link route.

- 2026-11-30T08:14:26+01:00 — The guide and compiler-managed link step are complete. The unpacked local package built and linked the guarded program from a clean working directory, including an output path with spaces. CUDA and Vulkan produced the expected reports, and the foreign object link still emitted its FFI declaration. The quick manifest records 4,190 passes and the conformance summary records one pass. Both command wrappers received SIGTERM after writing those reports. Five quick IR comparisons and zero new Praetor findings are recorded in target/abv-ergonomics/final/. The typed host-callable boundary remains the next milestone.

- 2026-11-30T08:44:42+01:00 — The [typed native host interface](2026-11-30-082906-abv-typed-native-call.md) is complete. The CLI and C entry share the scheduler. Each serial call owns a fresh device session, and tests verify full results and failed-call isolation on CUDA and Vulkan. Reusing a live device session and projecting the interface through a Briev import remain on this plan.

- 2026-11-30T09:40:30+01:00 — The [native Briev import](2026-11-30-090723-abv-native-import.md) is complete. Its run method takes checked buffer addresses through the existing alias grammar and delegates to the typed runner. Native calls and imported wrappers were qualified on CUDA and Vulkan. Persistent sessions remain on this plan.
