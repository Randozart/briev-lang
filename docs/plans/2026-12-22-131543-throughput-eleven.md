---
schema: "codex-work-plan/v1"
created_at: "2026-12-22T13:15:43+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "c183aa47c38a92c8bb00cf82dbdd2943a92e874c"
supersedes: []
superseded_by: []
related: []
---

# throughput-eleven

## Purpose

Batch 11. Reduce test and compiler latency, establish HIR and runtime experiment boundaries and reconcile upstream issues.

## Approach and alternatives

Profile the four-worker Tier 1 sweep at c183aa47c (268.251 s under contention, full 933.326 s). Prefer measured scheduling or instrumentation to stale caches. Preserve per-fixture compilation, ordering, diagnostics, architecture comments and proof contracts. Update smoke metrics guidance.

- No alternative selected yet; record any material tradeoff before implementation.

## Scope and documentation

Identify affected files, contracts and documentation before implementation.

## Verification

- Use same-input serial and parallel controls, reject missed coverage, no repeatable gain or mismatched outputs. Test malformed and empty metrics. Run applicable build, Praetor, quick and complementary gates. Runtime changes require full baseline and IR experiment before implementation.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-22T13:15:43+01:00 — Plan created before implementation.

## 2026-12-22 13:27 CET — concurrent reviews and experiment scope

Related [Batch 10](2026-12-22-115736-throughput-ten.md). Caduceus
dispatched odd briefs to Agnes Flash and even briefs to Cohere Command A.
These are review suggestions, subject to local verification.

1. Compare locked build/test/build Cargo artifact fingerprints. Dev dependencies
   enable bitflags std via rustix. Check fresh flags before blaming rustls.
2. Repeat the 168-fixture Tier 1 sweep at 4, 6, 8, 6 and 4 workers. Two
   library jobs bypass the link path. Compare all 166 program records and
   the 165 golden checks. Reject raising parallelism without consistent gains.
3. No duplicate groups in the first 166 metrics. Keep real builds, even if
   a subsequent group has matching IR. Validate alias handling and floors.
4. Isolate root parsing from import resolution before caching stdlib work.
5. The http_client_smoke and daily_use_smoke probes under contention spent
   10.09 and 5.38 seconds in codegen versus 2.92 and 1.01 in frontend.
   Instrument src/compile.rs under BRIEV_PHASE_TIMINGS, with no change to
   compile decisions. Report setup, shared analysis, validation and backend
   intervals nested in codegen. Require real nonoverlapping samples bounded
   by the enclosing duration, opt-in stderr and unchanged LLVM output in
   tests/frontend_timings.rs. Document in smoke-build-metrics.md. Reject
   empty or synthetic counts. Compare both debug and release builds.
6. Overwrite decisions still call AstAnalysis::overwrite_loops in backend/mod.rs.
   Retain statement identity and field checks until shadowed and conditional
   receiver writes have equivalent HIR evidence.
7. Compare summarize_escapes calls in allocation and owned-storage insertion.
   Require unchanged inputs before reuse across mutation or specialization.
8. tests/hir_verify_negatives.rs already rejects a forged empty conversion
   on a verified missing route. Run this control, avoid duplicating it.
9. Audit paired statement fallback in emit_hir_stmt.rs. Preserve pre-emission
   decline and the AST mode while measuring differences.
10. Strengthen proven_guard_is_elided_from_ir in src/backend/llvm/tests.rs
    with a positive emitted function floor and reachable trap control adapted
    from Agnes. Preserve the existing impossible-path assertions and move the
    adjacent wildcard rationale back to its test. Disprove by requiring a
    trap on the impossible path. Check emitted IR and linked boundary cases.
11. Profile hash capacity and growth separately before changing lowering.
12. Compare arena destruction and escape traces including early exits.
13. Require identical ordered queue extractions, including ties and emptying,
    before comparison with C. Equal cycle counts do not prove equal work.
14. Residency needs proof across aliased writes and synchronization.
15. Measure GPU busy time by union of intervals, elapsed by enclosing span.
    Reject the suggested sum of overlapping intervals as elapsed time.
16. Check GitHub issues and PRs. Verify hosted startup and public editor
    presence independently. No production deployment.

Keep existing architecture commentary. No syntax, ABI, runtime, device or
optimizer changes. Use external briev-eleven.cqkPAUUq for focused tests,
direct baseline probes, cargo build, Praetor deltas, quick and complementary
conformance. Full workspace before publishing. Retain four workers if
contended measurements cannot justify changing the default.

## 2026-12-22 13:35 CET — measurements and disproofs

The 4, 6, 8, 6, 4 runs took 176.79, 169.23, 159.03, 193.58 and
237.68 seconds. All 830 hashes matched their fixture baseline, and all
five runs built two library fixtures and checked 165 golden outputs.
Other builds overlapped later samples. Keep four as the default until
a controlled workspace comparison supports a change. Nine metrics tests
passed. The 168-record floor rejected the 166 executable records as
expected. Library fixtures have no executable link record.

The codegen timing test failed on the old compiler with zero reports
where one was required. On the instrumented debug driver, daily_use_smoke
spent 920047 us in shared analysis and 780689 us in the backend.
http_client_smoke spent 1907739 and 1862712 us respectively. Both
generated byte-identical LLVM against their uninstrumented runs.
Investigate repeated escape walks before prioritizing stdlib caches.

The old proof fixture had no live definition. The exported ABI wrapper
also lacks the guarded loop. Require the internal body. Substituting
the impossible guard in the reachable test failed with a missing trap.
Both corrected tests passed. Linked probes under the harness flags
returned zero for all four impossible cases. The always-true loop trap
fired for positive bounds only and the index-three trap fired only at
bound four among 0, 1, 3 and 4. See BUGS.md.

Final checks include the focused tests, source diagnostic comparisons,
the quick gate with a 2400-second wrapper timeout, complementary
conformance and workspace checks. Keep release measurements separate
from debug results. The historical benchmark baseline remains unchanged.
