---
schema: "codex-work-plan/v1"
created_at: "2026-12-29T14:34:23+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "c0e8a022eaa85a3f5f09323f06bbbe1576777272"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-29-132857-portable-only-hir-callables.md"]
---

# hir-callable-effects

## Purpose

Carry declaration identity through return and parameter effects for pointer safety.

## Approach and alternatives

Index one revision by DefId, map calls to compatible declarations, propagate writes back through actual arguments and preserve conservative name queries. Loss of any write under reordering, or contamination by an incompatible declaration, falsifies the design.

- A name-only union prevents lost effects but conflates unrelated calls. Reusing identities across revisions would misattribute effects.

## Scope and documentation

Pre-guard HIR, resource effects, overlap and escape checks, tests, BUGS, HIR architecture and roadmap. Preserve the rationale for wrappers and conservative ambiguity. No language changes.

## Verification

- Red/green reordered declarations, forwarding, ambiguity, exports and disjoint controls. Praetor deltas, build, quick, conformance, full and link checks. Evidence in ~/.cache/briev-callables-c0e8a022e.

## Results and evidence

DeepSeek V4.1 Flash proposed adversarial tests and reviewed the graph design.
Local tests reproduced the missing write (only 2 instead of 0 and 2),
export and receiver omissions, and an expired shadow erasing a parameter.
The first receiver implementation also conflated a wrapper's target with
another type's method. Call sites now carry declaration candidates and
receiver offsets from a single HIR binding projection. The legacy region
walker declines a proof when the name is ambiguous.

Checking method bodies exposed a false positive for a buffer returned
after element initialization. A separate control reproduced it outside
the standard library. The HIR proof refuses rebinding, earlier returns
and shared storage. All 44 pointer tests passed, including the native
and wasm32 probes. The preliminary Praetor comparison showed no added
diagnostics. See the external evidence directory above for final checks.
Kani remains opt-in. No device generation or benchmark changes.

## Change history

- 2026-12-29T14:34:23+01:00 — Plan created before implementation.
