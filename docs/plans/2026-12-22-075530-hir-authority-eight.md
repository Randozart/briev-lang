---
schema: "codex-work-plan/v1"
created_at: "2026-12-22T07:55:30+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "9d79ba8fb467cf56b5aaa4f5180f25ae20456a06"
supersedes: []
superseded_by: []
related: []
---

# hir-authority-eight

## Purpose

Extend checked HIR decisions, test correctness and measure duplicate work, runtime and GPU limits.

## Approach and alternatives

Delegate sixteen independent briefs. Retain AST controls for debug, audit and unsupported cases. Use proofs before representation changes and matched outputs before timing.

- No alternative selected yet; record any material tradeoff before implementation.

## Scope and documentation

Identify affected files, contracts and documentation before implementation.

## Verification

- Baseline 9d79ba8fb, 5561 active tests and 168 audited programs. Require mutation controls, parity, quick, complementary conformance, full, Praetor delta and source freshness. Reject any unexplained IR change or lost coverage.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-22T07:55:30+01:00 — Plan created before implementation.

## 2026-12-22 07:57 CET — scope and controls

Follow [batch seven](2026-12-21-232928-authoritative-hir-seven.md).
Preserve the rationale and update backend contracts for dependency,
loop shape, collection and lifetime decisions. Keep existing fallback
semantics. A counted closure must prove unused control work is skipped.
Check conditional joins against typed child facts. Do not equate aggregate
handles by name or introduce storage requirements. Qualify changes to
cache invalidation and worker scheduling separately. Retain all fixtures.

Use clean isolated parent and candidate runtime suites for performance
evidence. Retain the full table and reject speed claims on unmatched
outputs, unequal work or unrepeatable measurements. Investigate queue,
arena, SPSC, accelerator and Rubedo costs separately. Check upstream
issues against user-visible reproductions. Verification includes both
HIR modes, audited Tier 1 hashes, focused tests and repository gates.

## 2026-12-22 08:15 CET — integration and review

Six DeepSeek Flash briefs returned drafts for dependency analysis,
lifetimes, compiler cache identity, arena, SPSC and accelerator experiments.
Automatic review timed out or disconnected on the ten other calls,
including their retries. Integration uses the returned drafts and previous
branch-test work. No substitute model was dispatched.

The shared selector includes eight results. Controls count the exact
producer calls in all four mode combinations. Injecting an empty success
against a cycle triggered dependency drift. Prior code accepted stale
conditional types and lost a unanimous match result. The focused run
passed 42 tests. The original fixture cache failed the same-content
compiler relocation test. Six cache tests passed after repair.
See [backend contracts](../architecture/backend-contracts.md).

The fresh parent matched C on all 42 timed rows. Its linked SPSC loop
keeps the atomic accesses and the apparent in-loop allocation is guarded
by stdout initialization. The arena driver retains region cleanup paths.
The accelerator executable includes both resident launch and download
calls. Static presence alone cannot establish their dynamic frequencies.
Preserve memory ordering and measure launch counts before changing
dispatch. The queue benchmark uses a counter-only C comparator. None
of these observations justifies a compiler rewrite on its own.

The upstream main revision matched the local parent. Issues 289 and
332 remained open. The public welcome HTML lacked the embedded editor
elements. No deployment or issue transition was attempted.
Private verification logs use suffix 25. Check source hashes, release
IR, benchmark outputs, Python tooling, Praetor, docs and all native gates.

## 2026-12-22 09:02 CET — qualification

The seventh DeepSeek response covered handle conversions. Before routing
the two concrete conversions, prove the actual value carries a single
address and the destination explicitly declares the Data protocol. A
fallback category cannot warrant a cast. The audited and default sweeps
each covered 168 programs with byte-identical IR against batch seven.
Of 17,627 casts, 14,583 were routed, 1,698 had empty paths and 1,346
had missing paths including 1,344 generic deferrals. All eight paired
AST and HIR emission comparisons were byte-identical.

The host quick gate passed 4,833 tests after updating the one unanimous
match snapshot. Complementary conformance covered 444 sources. Python
checks passed 81 tests and one Rust doctest passed. Praetor still reports
2,144 diagnostics. The [runtime table](../../benchmarks/results/2026-12-22-hir-authority.md)
records all 42 matched rows. Repeat isolated runs before drawing timing
conclusions.

An earlier local Rubedo trace recorded 511 host-to-device transfers of
8,355,840 bytes each (1,275.42 ms), 512 downloads of 983,040 bytes each
(141.46 ms), 511 graph launches and 1,640 stream synchronizations
(6,764.8 ms of API time). Waits may overlap device work. Test residency
with transfer counts and output parity before attributing cost. This
trace predates the candidate.

## 2026-12-22 09:06 CET — full workspace evidence

The sandboxed full gate ran 5,564 tests with 5,559 passes, five failures
and 23 additional skips. The four daily-use failures (server, TCP, Unix
and Tier 1 corpus) all passed in the host quick manifest
`20261222T073635Z-3f1bad037bc6`. The remaining nonblocking transport
test passed separately with host sockets, one run and zero skips.
This is split verification. Host full-suite approval timed out twice.
Nine of sixteen delegation briefs still lack usable responses.
