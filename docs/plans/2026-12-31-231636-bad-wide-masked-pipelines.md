---
schema: "codex-work-plan/v1"
created_at: "2026-12-31T23:16:36+01:00"
timezone: "Europe/Amsterdam"
status: "active"
baseline_commit: "6a304065cab7dfacf2d82cd1878a074b93ce72aa"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-31-225412-bad-counted-pipelines.md"]
---

# bad-wide-masked-pipelines

## Purpose

Remove the two-input restriction and add whole-pipeline masks to BAD-009.

## Approach and alternatives

Preserve the short register ABI. Stage longer or masked inputs in a private aligned operand table and use a running byte offset. Classify mask groups before data access, check every array including mask for overlap, reuse counted bounds.

- Separate passes alter aliasing. Restricting arity to available argument registers needlessly exposes ABI differences.

## Scope and documentation

Linux .bad script lowering, tests, ledger, SPEC, architecture, Learn Briev, roadmap and example. Retain shared compiler target and local preview for reuse.

## Verification

- Disprove with third-input alias, masks guarding inaccessible data, excessive dynamic counts and differential native/QEMU execution. Run build, quick, conformance, integrations, IR, matrix, wasm, browser, local site, links, Clippy, Praetor and secret checks. Evidence in private stage34.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-31T23:16:36+01:00 — Plan created before implementation.

- 2026-12-31T23:20:32+01:00 — DeepSeek Flash drafted the many-input test and mask classifier and reviewed static storage. Corrected its fixture and computed expectations independently. Reused the existing mask classifier. Initial 30 tests, 144 randomized programs, guard-page checks, overlap and 260-input runs passed. Baseline rejected the third input. Final commands in private stage34 run, gates.sh, kernel, check, lanecheck, manycheck, long.py, vector-random.py and site/run, plus Praetor, grammar, links and secrets.
