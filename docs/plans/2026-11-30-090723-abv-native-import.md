---
schema: "codex-work-plan/v1"
created_at: "2026-11-30T09:07:23+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "efefca5e88a71bfc9550993ae9398371e378e266"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-11-30-080303-abv-host-ergonomics.md", "docs/plans/2026-11-30-082906-abv-typed-native-call.md"]
---

# abv-native-import

## Purpose

Import an accelerated reactor through an alias in native Briev and call its typed interface without a hand-written C host.

## Approach and alternatives

Use the existing import alias and ordinary method call. Project a checked fixed-size buffer signature from the same runner metadata used by the C interface, lower through existing foreign bindings, and link the existing generated runner. Keep the reactor separate from the caller and give the first increment the same fresh serial lifecycle. Retain explicit caller-owned buffers and status. Alternatives are a new call grammar, grafting reactor nodes into the caller, or using untyped element pointers; these lose existing language semantics or shape checks.

- No alternative selected yet; record any material tradeoff before implementation.

## Scope and documentation

Native Briev import resolution, type checking and CLI link, GPU runner projection, guides, spec and architecture. Preserve standalone .abv and existing imports. Record generated symbol naming and the lifetime contract beside the implementation.

## Verification

- Test a native .bv caller on CUDA and Vulkan, twice with different inputs and all output slots checked. Test import aliases, scope isolation, wrong size and element type, unsupported modules/targets, and the documented commands. Run quick, conformance, build, Praetor and applicable backend gates. If type checking accepts a mismatched buffer or build and check disagree on the projected shape, revise the boundary.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-11-30T09:07:23+01:00 — Plan created before implementation.

- 2026-11-30T09:22:01+01:00 — The native CLI compiles the imported reactor in memory with its own tuning scope and projects its emitted typed buffer table through the existing alias receiver. An ordinary method takes typed addresses to avoid copying arrays at the Briev call boundary. The existing runner owns staging and publication. A generated adapter serializes calls over the shared runtime. Restrict this increment to one Linux x86-64 module with an ordinary host-callable schedule. The full integer and Float32 caller tests pass on CUDA and Vulkan, including repeated calls, guarded-off arrays and a rejected overlapping output. Final gate and package logs are in target/abv-import/final/.

- 2026-11-30T09:40:30+01:00 — Native check, IR validation and link pass for direct and selectively imported Briev callers. CUDA and Vulkan both pass the Int and Float32 all-element oracles, repeated calls, guarded-off outputs, overlap rejection and a downstream native node guard. The unpacked compiler built the guide example, which returned 11 42 on both lanes. The quick gate passed 4,190 tests, the complementary conformance sweep passed, and the device regression suite passed four tests on each lane. Full IR determinism passed 13 cases, the installed clang matrix passed three cases, and Praetor found zero new diagnostic sites. Source hashes and logs are in target/abv-import/final/.
