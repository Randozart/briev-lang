---
schema: "codex-work-plan/v1"
created_at: "2026-12-30T18:52:53+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "992115e316049d822ed53911ea3ec21885415625"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-30-182437-bad-scope-boundaries.md"]
---

# bad-private-control

## Purpose

Record unqualified call policy and implement private helper control flow with acyclic nested CALL

## Approach and alternatives

Share script flow lowering with fresh helper label namespaces. Check mixed cycles. Save incoming link and align call frames after allocation. Keep explicit boundaries binding.

Unqualified calls give optimization freedom but continue to expand inline today. OPT-01 should choose per target and site using legality, size, frequency, register pressure, constant arguments and instruction cache costs. Record alternatives, estimates, evidence and constraints in the portability ledger. Consider partial inlining, constant specialization and tail calls later. Explicit INLINE and CALL remain binding. Reject wrong results, misaligned frames, cycle acceptance or leaked labels.

## Scope and documentation

Private scalar definitions, parser flow, backend ABI, tests, sample, SPEC section 20, dialect guide, Learn and roadmap. Defer callable spills and optimizer implementation.

## Verification

- Run nested helpers, two inline copies, label isolation, recursive errors, three CPU runtimes and ABI assertions. Run quick, conformance, clippy, Praetor, IR, matrix, web, links and secrets.

## Results and evidence

Clean 992115e31 baseline. DeepSeek Flash reviewed link preservation, mixed cycles and label hygiene. Private stage11 evidence.

## Change history

- 2026-12-30T18:52:53+01:00 — Plan created before implementation.

- 2026-12-30T18:59:46+01:00 — Each expansion uses an independent flow region. Reject mixed cycles. Enforce a separate analysis budget for loop replays. The initial invoice example spilled on AArch64 and RV64 until private bodies gained the extended CPU bank. Save link registers and account for all x86 saves after allocation. All 25 scalar tests passed during development. Final private stage11 evidence via run, kernel, gates.sh, end, grammar, comparative Praetor and hygiene.
