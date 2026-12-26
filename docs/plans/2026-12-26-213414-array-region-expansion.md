---
schema: "codex-work-plan/v1"
created_at: "2026-12-26T21:34:14+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "f537c07745e5da01aa12dc6a645d11cde7045f55"
supersedes: []
superseded_by: []
related: ["2026-12-26-205955-native-stability-guard-contract-and-application.md"]
---

# array-region-expansion

## Purpose

Bound repeated identical callee analysis blocking AssemBLOCK qualification.

## Approach and alternatives

Measure exact contexts, then deduplicate only in the same root traversal and effect sink. Match stack, callee and complete initial callee state. Keep argument effects and incomplete summaries. Prefer exact equality over a normalized key until the profiler proves normalization necessary.

The previous release probe took 4.078 s at depth 20 with two identical
calls per definition and 0.111 s with one. Both AssemBLOCK controller
variants sampled in the array-region pass. Count unique expansions and
duplicates in the actual traversal. The hypothesis fails if repeated
contexts are rare or the build still spends most of its time elsewhere.
The comparison measures compiler checking time. There is no change to
emitted runtime strategy.

Each root owns a monotonic set of effects and a completeness flag. A
duplicate can reuse the contribution already in that sink. Arguments
still execute the analysis at every site. Key by the current stack, callee
and exact bound callee state. Keep recursion and depth refusals before
lookup. Cap retained contexts per traversal and keep walking uncached
contexts when that limit is reached.

## Scope and documentation

Update array region analysis, its in-module tests and BUGS.md. Record regional proof boundaries in the source rationale. Retain measurement and test logs in briev-guard-region.nGxp1L in the local cache.

## Verification

- Compare prior release timings on the one-call and repeated-call DAG. Check region and completeness equivalence including recursion, pointer offsets and loop domains. Qualify AssemBLOCK and run quick, conformance, Cargo build and Praetor.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-26T21:34:14+01:00 — Plan created before implementation.

## Initial controls

Nine focused tests passed. The depth-20 repeated graph retains 20
contexts while skipping 20 duplicate body walks. Its one-call control
retains 20 contexts with zero duplicates at layer20. The initial
AssemBLOCK profile shows academyLocalSaveAttempt and academySaveAttempt
reaching the retention cap and skipping more than 2,400 repeats each.
Exact reuse alone may be insufficient for the largest roots. An upper
bound on work would need an audit of every consumer of incomplete
region summaries and a test that forces the fallback.

Kintsugi reviewed the memo key and emphasized retained argument effects
and scope isolation. GLM reviewed the monotonic sink argument.
The implemented controls distinguish roots, offsets, loop bounds and
recursive refusal.

## Precision boundary

The concurrency gate uses exact disjointness to decide which independent
reactive pairs require explicit classification. A broad work cutoff
could change that decision by falling back to whole-root conflicts.
Keep the existing uncached walk when retention fills. A future design
can investigate removing irrelevant ancestor names from the key only
after proving that they cannot affect recursion or the depth limit.

## Release comparison

The depth-20 source checks succeeded in each of three trials per shape.
Median wall times on the shared host were:

| Calls per definition | Baseline | Updated |
| --- | ---: | ---: |
| 1 | 0.121 s | 0.105 s |
| 2 | 3.864 s | 0.106 s |

This isolates compiler checking latency. The application still needs its
own compile and browser result. The focused region suite, complementary
conformance and both Cargo build profiles passed before final quick.

The optimized AssemBLOCK build with direct Boolean equality reached
practiceFailure before timing out at 240 s. At least 59 roots reached
the context retention limit. The browser test requires a completed
bundle and remains pending. The result supports exact reuse for repeated
contexts, while showing that it does not yet qualify the full application.
