---
schema: "codex-work-plan/v1"
created_at: "2026-12-21T23:29:28+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "d3cef7126b98f23d25ccc838f111713e5ce265f5"
supersedes: []
superseded_by: []
related: []
---

# authoritative-hir-seven

## Purpose

Make checked HIR authoritative for another analysis boundary and reject stale facts before emission.

## Approach and alternatives

Review parallel DeepSeek implementations. Preserve AST parity controls and conservative fallback for unsupported inputs. Reject unproved representation equivalence and benchmark-specific recognition.

- No alternative selected yet; record any material tradeoff before implementation.

## Scope and documentation

Identify affected files, contracts and documentation before implementation.

## Verification

- Start from d3cef7126 with 5559 active tests, 168 audited programs and two concrete route gaps. Require negative mutations, parity, quick, complementary conformance, full, Praetor delta and doc checks.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-21T23:29:28+01:00 — Plan created before implementation.

## 2026-12-21 23:31 CET — scope and decision criteria

Follow [batch six](2026-12-21-210324-checked-feedback-batch-six.md).
Move tail classification and loop eligibility for the final HIR revision
into analysis. LLVM must consume the pair together, after release insertion.
Keep the reordered AST path as a control. Earlier ownership passes see a
different program revision and cannot blindly reuse this pair. Preserve
the barrier and iteration-region checks. Update backend contracts and
module rationale. Use existing parity fixtures plus a deliberate broken
plan to check diagnostics. Reject any unexplained IR change, loss of a
cleanup boundary, or mismatch in definition sets.

Independent briefs cover aggregate conversion proofs, duplicate analysis,
smoke and conformance coverage, timing evidence and four C comparisons.
The [parent runtime table](../../benchmarks/results/2026-12-21-counted-loops.md)
is the reference. This step makes no throughput claim. Any proposed
runtime optimization needs its own generated-IR experiment first.

## 2026-12-21 23:38 CET — integration

Sixteen DeepSeek V4.1 Flash briefs launched. Fifteen returned drafts.
The smoke review reached its response limit. The paired tail analysis,
shared analysis wiring, density and modulo checks, parity fixtures and
Rubedo evidence checks informed the implementation. Keep the existing
ownership semantics. No proposal proved the two remaining aggregate
casts. Matching a type name or simply adding fields to a primitive
would not establish a representation.

The parity corpus covered 275 programs with zero mismatches or skipped
programs. Deliberately marking a recursive function with deferred cleanup
as loop-eligible tripped the tail-loop assertion. A malformed Unicode
separator incorrectly produced accepted timing records before the fix.
All 14 focused timing and driver tests passed after the repair.

Keep hash capacity and queue representation experiments separate from
the published C results. The queue reference is a counter. Compare
extraction checksums before timing real queues. Verify interval sums
at five-million boundaries and measure arena reset costs only with
matching lifetimes. No published benchmark was altered.

Final checks use cargo build, quick, complementary conformance, full,
Praetor comparisons and release Tier 1 IR hashes. Logs are retained
privately under the batch seven run suffix 24.
