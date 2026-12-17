---
schema: "codex-work-plan/v1"
created_at: "2026-12-16T15:44:48+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "022a3847973c1aaa9be42ffd11992dab38984800"
supersedes: []
superseded_by: []
related: []
---

# ordered-worker-phase-publication

## Purpose

Extend #270 coverage to the four downstream briev-infer phase programs.

## Approach and alternatives

Keep the shared pre-release guard sampling. First test a post-completion publication shape using existing node and synchronization semantics. For in-body publication, require evidence that every worker's phase accesses precede publication, including release/acquire ordering and counter reuse. Preserve guard facts only for code that can still rely on them.

- No alternative selected yet; record any material tradeoff before implementation.

## Scope and documentation

Identify affected files, contracts and documentation before implementation.

## Verification

- On b5ce7a663 the scalar two-worker control gives 2 in 32 runs, while q15_reactor, q16_reactor, q17_mtp and q18_chat all fail check --validate at the thread gate. Require focused positive and negative worker fixtures, emitted guard and barrier order, then all four downstream builds and runtime golden parity when their model assets are available.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-16T15:44:48+01:00 — Plan created before implementation.

### 2026-12-16T15:44:48+01:00 — Downstream reproduction

Build on [ordered threaded eligibility](2026-12-16-073116-ordered-threaded-eligibility.md).
All four motivating sources pass the type-only check. The native validation
path rejects each one for concurrent access to the mutable phase. In Q15,
worker-zero nodes can advance `rph` in the same phase where other worker
nodes use it as their eligibility guard.

DeepSeek 4.1 Flash proposed explicitly proving the completion
happens-before chain and keeping stale guard facts out of the publication
node. First establish how the existing worker completion barrier can
license an ordinary next-tick publisher. Test whether removing
guard-derived assumptions is sufficient for same-tick bodies. If an
ordinary body read can still race with a phase write, leave that body
rejected. Require prior effects from every worker to reach the publication
boundary before reusing its completion counter.

Inspect the thread planner, resource summaries, LLVM worker body
assumptions, and the runtime barriers. Update SPEC and the thread
architecture docs if eligibility or the publication boundary changes.
The minimal control and downstream validation logs are in
`/tmp/briev-followups-89c16d3b0/270/`.

### 2026-12-16T15:47:24+01:00 — Existing publication control

Two workers write disjoint results and completion flags. A worker-zero
publisher is eligible only when both flags were true in the sampled state.
The native binary printed `42` in 32 runs. The emitted main samples guards
before release and waits for worker completion before the next iteration.
Removing the second completion condition makes the publisher coeligible
with the second worker and the thread gate rejects it. See `next_tick.bv`
and `premature.bv` in the evidence directory. This establishes a migration
path using existing syntax while the original downstream bodies remain
rejected.

- 2026-12-16T21:45:06+01:00 — At aef52521b a repeated epoch handoff with both completion guards rejected a worker and publisher as conflicting because the thread gate lacked a proof for opposite relations over the same sampled operands. Reuse the comparison relation mask already used by the concurrency gate. Only apply it within the existing plain/stable guard conditions and ordered sampling fences. Reject the missing second completion guard; verify four epochs in both linked native emitters. This is post-completion publication coverage; in-body publication and downstream migration remain distinct. Run focused thread tests, quick, complementary conformance, build, and the required full shared-analysis gate before push.
