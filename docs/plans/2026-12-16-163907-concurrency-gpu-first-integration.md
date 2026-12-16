---
schema: "codex-work-plan/v1"
created_at: "2026-12-16T16:39:07+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "227bd632e98227650ab187296635f6c879ecc992"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-16-153840-gpu-guarded-write-eligibility.md", "docs/plans/2026-12-16-154448-ordered-worker-phase-publication.md"]
---

# concurrency-gpu-first-integration

## Purpose

Start native scheduling, shared memory, GPU eligibility, and prepared-device residency in parallel.

## Approach and alternatives

Use DeepSeek 4.1 Flash for independently reviewable changes and controls. Integrate the GPU rejection diagnostic and qualify the element-atomic boundary first. Keep native phase publication and prepared execution in dedicated probes.

- No alternative selected yet; record any material tradeoff before implementation.

## Scope and documentation

Identify affected files, contracts and documentation before implementation.

## Verification

- Baseline 227bd632e rejects AtomicAddAt# natively and reports a host-local error for both guarded and unguarded GPU write probes. Use positive and negative controls, AST/HIR parity where applicable, quick, complementary conformance, build, and the full gate before pushing shared analysis changes. Keep artifacts in /tmp/briev-parallel.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-16T16:39:07+01:00 — Plan created before implementation.

## First integration

For #272, retain the successful host emission path, even for a counted
node. When host emission fails for a node whose work-item bound was
proved and kernel eligibility was rejected, use the typed rejection
reasons for that node. This handles mixed schedules and avoids rejecting a
supported scalar host node based only on the count. Exercise a guarded
write and the existing valid mixed and pure GPU runner controls.

For #276, qualify release/acquire publication on two native workers and
the existing pointer CAS control. Native element-addressed emission has
unchecked array shape, width and subscript assumptions, so admitting an
intrinsic by name would be unsafe. Record the missing operand and bounds
validation before enabling that path.

The target/device check here must stay separate from emitted artifacts.
CUDA and Vulkan did not enumerate usable hardware in the initial check.

## Evidence and continuing slices

DeepSeek proposed surfacing typed GPU reasons before runner generation.
The integrated diagnostic uses those reasons only when the rejected
counted node also fails host emission. This preserves current host
behavior and covers a rejected node alongside an eligible kernel.
The baseline reported `let row` as a host statement. The candidate
reports the rejected `write_rows` kernel and the cross-work-item write.

DeepSeek identified missing bounds, ordering and physical-width checks
on native element-addressed atomics. Publish a two-worker pointer atomic
regression now and track native element-addressed validation separately.
Both emitters produced release/acquire IR and returned 42 in 32 runs
each. A pointer CAS control returned the observed value on both success
and failure. The worker fixture exercises cross-thread publication with
an existing reactor barrier, so it does not isolate atomic ordering from
that barrier.

The scheduling brief recommends a later publisher after both fired
members complete, with repeated rounds and a premature-publication
control. The residency brief separates odd byte tails, counter re-arming
and stable resident weights. Existing prepared runner tests supply the
test interface. Device execution requires a working CUDA or Vulkan
driver. Record independent output and transfer evidence before timing.

## Repeated native phase control

The parallel scheduling brief yielded a repeated publisher probe using
an explicit reset phase. Both workers finish before the publisher reads
their results. The probe returned 42 for one round and 10794 for 257
rounds, sixteen times each. Removing the second worker's completion
condition made the thread gate reject the overlapping result access.
The ordinary-node pattern qualifies the workstream's acceptance fixture.
Native sync groups and the downstream inference workloads still need
their planned checks.
