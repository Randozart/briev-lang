---
schema: "codex-work-plan/v1"
created_at: "2026-12-29T18:32:52+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "6ac1080e9f9a483996a9e38c806af24632612eaf"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-29-165215-hir-function-values.md"]
---

# hir-authority-and-native-qualification

## Purpose

Execute the sixteen-stream migration, starting with resource writes, alias joins, region safety and qualification.

## Approach and alternatives

Use HIR lexical keys and converged storage roots. Reject a migration that misses a write or licenses disjointness with an unknown root. Measure compile paths separately.

- A name-only union incorrectly conflates independent locals. Preserve a conservative AST fallback for incomplete HIR.

## Scope and documentation

Resource analysis, HIR, tests, BUGS and architecture. Preserve rationale for hidden writes, ABI and layout freedom. No syntax changes.

## Verification

- Negative controls, pointer integration, cargo build, quick, conformance, full, Praetor deltas, offline Lychee and frozen checks in ~/.cache/briev-writes-6ac1080e9.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-29T18:32:52+01:00 — Plan created before implementation.
- 2026-12-29T18:33:59+01:00 — The first isolated benchmark archive lacked plugins. Discard its run as setup failure and provide the complete tracked resource tree before retrying.
- 2026-12-29T18:35:04+01:00 — The first resource-complete archive lacked generated accelerator runtime archives. Copy both local archives and record hashes for a separate accelerator retry.

## 29 December integration record

Agnes reviewed write projection. DeepSeek Flash reviewed region completeness
and prepared-body reuse and supplied a code proposal. Integration kept the
immutable check active even when a rewrite is available. Silently returning
an empty diagnostic list there would bypass overlap checking.

| Stream | Current result or next acceptance test |
|---|---|
| 1. Resource writes | Record target occurrences in HIR. Check scalar and array shadowing and a write after leaving a shadowing scope. |
| 2. Logical regions | Reject an incomplete read or write even with a known access to the same array. Preserve private scratch precision. The affine evaluator remains AST-based. |
| 3. Function values | Reuse the call-only edit from preparation. Nested and escaping aliases still need target and lifetime evidence. |
| 4. Control flow | Invalidate changes inside expressions at enclosing joins. General path-specific alias retirement remains open. |
| 5. Transitive effects | Exercise expression writes and two possible pointees through callers. Keep unknown fields conservative. |
| 6. Migration inventory | [Architecture](../architecture/hir-authority.md) identifies AST fallback, observability, scalar edges and regions. Inventory other consumers before claiming exclusivity. |
| 7. Ownership | Next compare per-owner last use with independent release traces across exits and loops. |
| 8. Proof dependencies | Recheck after a rewrite. Require dependency mutation tests before persistent hits. |
| 9. Emission state | Trace widths and representations with emitted values across function boundaries. |
| 10. Transformation checks | Require independent behavior comparisons with deliberately invalid transformations. |
| 11. Frontend reuse | Retire the separate alias candidate lowering and declaration index. Measure rewrite-heavy and ordinary programs separately before claiming speed. |
| 12. Incremental compilation | Compare clean and edited dependency closures with forced misses. No persistent cache change. |
| 13. Developer feedback | Record build and gate durations separately. Preserve the complementary conformance selection. |
| 14. Runtime optimization | No lowering tuning here. Require actual linked IR experiments and same-geometry equality before implementation. |
| 15. Benchmarks | Isolate the pre-change release suite and retry the accelerator row with runtime archives. Concurrent timing is provisional. |
| 16. Applications | Compare Rubedo fixture output with golden files. Broader Rubedo and AssemBLOCK qualification remains separate. |

### Counterexamples

The baseline failed local shadowing and transitive match writes. A first
region probe had a formal parameter, which disables precise regions at
the entry. Replacing it with a state flag exposed both false negatives.
The summary contained only index zero and still claimed completeness.
The first repair failed a guarded match that retained index one and
unnecessarily disabled disjointness for a private fixed array. The revised
tests cover all four failures, those two additional controls and a passing
two-root forwarding control. The focused run passed 62 tests before the
final extraction of let binding logic. Praetor found no new diagnostics
after extraction, with the analysis count down from 389 to 386.

### Application baseline

Rubedo at 50d7cb3, using the release compiler at 6ac1080e9, matched the
goldens for a1_fixture, a1_memory, a1_backend and a1_session. The a1_plan
fixture failed the nonzero divisor requirement in pad_up at n % align.
Do not weaken the proof to admit this fixture. The app harness must run
the executable inside the output directory. Discard the first invocation
that tried to execute the directory itself. No sibling files were changed.
