---
schema: "codex-work-plan/v1"
created_at: "2026-12-22T10:05:17+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "93d8ee7a5ba08f16a94c261ab12fc8dcb62dc613"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-22-092042-hir-authority-nine.md"]
---

# checked-liveness-nine

## Purpose

Integrate reviewed Batch 9 proposals for explicit HIR parity and regression coverage.

## Approach and alternatives

Compare both liveness fields and reclamation plans in audit mode. Keep release diagnostics and AST fallback. Test fixture inputs and deterministic failure reporting separately.

- Keep independent controls for auditing. Reject unconditional duplicate computation if a counted selection and the same release IR establish parity.

## Scope and documentation

Backend, tests, BUGS and backend contracts. Preserve comments on ownership, diagnostics and source order. No representation changes without evidence.

## Verification

- Force mismatches. Compare 168 default and audit IR hashes and cast counts to d40637a9c. Build, quick, complementary conformance, full, Praetor delta and link checks. Keep logs in private dispatch26 evidence directory. No runtime optimization claims.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-22T10:05:17+01:00 — Plan created before implementation.

## 2026-12-22 10:09 CET — returned drafts and controls

DeepSeek V4.1 Flash returned cache and hash proposals. Fourteen other
briefs timed out in input review, including a file-based dispatch retry.
Use the cache proposal with the actual Cache API and distinguish explicit
assignment, replacement and removal. Mutate the override path to confirm
the test detects loss of the input. Preserve the existing ambient filter.

The [42-row baseline](../../benchmarks/results/2026-12-22-hir-authority.md)
covers the same compiler sources. The isolated hash experiment held C
unchanged except for its capacity and Briev unchanged except for its
capacity. At ten million inserts, eight rotated runs per arm matched both
five-million checkpoints. Provisional mean seconds for N and 2N were
0.958 and 1.057 in Briev, 0.224 and 0.280 in C. The gap persists at
both capacities. The proposed preemptive rehash in C would change the
workload. Briev checks count before insertion, so N distinct inserts into
N slots never enter the growth branch. Keep published comparisons intact.

## 2026-12-22 10:10 CET — fixture regression

Filtering explicit overrides through the ambient filter made the two
different settings produce equal hashes. The new assertion failed on
that equality. Restoring the original implementation passed seven cache
tests. The change is test-only. No production cache, HIR or compiler
output changed. Retain the HIR work for a completed implementation brief.
No new layout or ownership contract is introduced. Validate this commit
with the quick gate, conformance, cargo build, the focused binary tests,
Praetor delta and link checks. Full remains required before publishing
shared analysis. Evidence is stored outside Git under dispatch26.
