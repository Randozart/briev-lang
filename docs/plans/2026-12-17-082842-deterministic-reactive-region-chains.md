---
schema: "codex-work-plan/v1"
created_at: "2026-12-17T08:28:42+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "1db97d791de706a4b2c3af1bad0b641a12102c0c"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-17-082227-document-ordered-worker-phase-migration.md"]
---

# deterministic-reactive-region-chains

## Purpose

Fix the q18 debug HIR/AST region-analysis panic discovered in #270 qualification.

## Approach and alternatives

Inspect the existing greedy chain traversal. Keep its legal edges and length priority while choosing extension variables in lexical order and using an explicit tie break when chain lengths match. Preserve HIR authority and the AST debug oracle. A policy that stops at every fork would change the optimization strategy and needs separate evidence.

- No alternative selected yet; record any material tradeoff before implementation.

## Scope and documentation

Share the graph-only chain traversal between HIR and the debug AST oracle while keeping each path's fact extraction independent. Update the HIR region rationale and BUGS.md. DeepSeek Flash identified the write-set choice at a fork and proposed the four-callable regression. Baseline q18 debug build repeatedly shows mismatched chains following different valid variables after rsetup. The existing release program builds.

## Verification

- Use a branching four-callable regression with a deterministic expected chain, compare opposite insertion orders and both analyses, then rebuild the migrated q18 in debug and run all required gates. Reject the hypothesis if the real debug fingerprints still disagree after deterministic traversal.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-17T08:28:42+01:00 — Plan created before implementation.

- 2026-12-17T08:35:20+01:00 — All 17 focused region tests passed, including the two source orders for a branch with equally valid extensions. The real pre-fix q18 failure was observed in debug native build. Check the post-fix debug build before freezing. Logs under /tmp/briev-explain-integration/region-fix/.

- 2026-12-17T08:38:58+01:00 — Freeze after the effective source review. Recheck the focused test inventory and run quick, complementary conformance, cargo build, Praetor in src/analysis and src/hir, and the full gate before pushing shared analysis. Keep the environment cache available so the existing local Git dependency fixtures can run.

- 2026-12-17T10:14:00+01:00 — Merged after combined verification with the explanation reports. Quick, conformance (1 test, 4,281 skipped), cargo build, Praetor source checks (existing warnings only) and full workspace gate (5,074 passed, 21 skipped) passed. Implementation commit bbebb6012.
