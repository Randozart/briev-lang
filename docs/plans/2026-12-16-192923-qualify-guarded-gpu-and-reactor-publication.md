---
schema: "codex-work-plan/v1"
created_at: "2026-12-16T19:29:23+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "7eac934b05a4df1eb90f8fa6be2e4ec40bdb5263"
supersedes: []
superseded_by: []
related: []
---

# qualify-guarded-gpu-and-reactor-publication

## Purpose

Record the verified prerequisites for #272 and #270/#273 before changing eligibility.

## Approach and alternatives

Solve device guard lowering independently of cross-item ownership, and use an explicit worker completion protocol before admitting in-body phase changes. Compare per-site injectivity with pairwise disjointness and distinguish next-tick sampled publication from in-body acquire evidence.

- No alternative selected yet; record any material tradeoff before implementation.

## Scope and documentation

Identify affected files, contracts and documentation before implementation.

## Verification

- Keep the paired bitvector proof controls, structured SPIR-V validation, AST and HIR parity, and four downstream reactor goldens. Require a real GPU for claims about kernel execution. Review changes in shared analysis with the full gate before push.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-16T19:29:23+01:00 — Plan created before implementation.

## GPU qualification (#272)

The guarded row store failed eligibility at `f8c30742b`. When rewritten
to an already-disjoint `y[i]` store, both GPU routes reached the
shared guard capability and rejected the body. The next implementation
slice should add structured SPIR-V branching independently, retain the
PTX fence until that backend qualifies, and require a uniformity proof
for guarded operations that use a workgroup barrier.

Under a 32-bit bounded item domain, the two-item SMT control found no
collision with both lane guards. It found a collision with one guard
removed. It also found a collision between two individually injective
store sites with row indices offset by one. The eventual ownership
proof must check all potentially aliasing sites. DeepSeek proposed the
structured selection lowering and reviewed the proof boundary. See the
[GPU plan](2026-12-16-153840-gpu-guarded-write-eligibility.md).

## Native phase publication (#270 and #273)

Both emitters ran the post-completion publisher and printed 42.
Removing the second completion guard reproduced the cross-worker refusal.
The in-body publisher still fails even in the reduced control with an
acquire read. In the actual q15 fixture, the reader polls via plain
`Load#` while the writers increment through `AtomicAdd#`. That read
cannot supply acquire evidence. Verify completion for every worker and
counter reset across epochs before changing gate acceptance. See the
[reactor plan](2026-12-16-154448-ordered-worker-phase-publication.md).

## Device atomics (#276)

The old and new compilers produced byte-identical Vulkan images for
`atomic_inc.abv`. The Vulkan 1.3 validator rejected the
SequentiallyConsistent memory semantics. Keep this failure distinct from
the native address qualification and preserve the declared ordering when
choosing a device lowering. The test inputs, solver outputs and build logs
are in `/tmp/briev-open-work/batch/`.

- 2026-12-16T21:56:26+01:00 — At cf493650c, both AST and HIR paths emitted SPIR-V and PTX for a kernel storing y[i] and y[i + 1], with i in 0..128 and 129 output slots. Work items 0 and 1 can both write y[1]. The negative result is an emitted-kernel admission defect even without guarded stores. A same-owner control with both statements writing y[i] also emitted as expected. Add this pair to the ownership obligation and retain the same-owner control when testing the checker. Source, emit logs and generated images are under /tmp/briev-next-batch/gpu-pair-probe. No device output claim follows from emission.
