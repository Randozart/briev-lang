---
schema: "codex-work-plan/v1"
created_at: "2026-12-14T23:37:25+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "5fcd8119b26fdb0f5d16297ec211c4609151387c"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-14-225220-process-global-ownership.md"]
---

# ownership-diagnostic-and-upstream-triage

## Purpose

Record the ownership diagnostic contract and the next native-stability fixes against upstream main.

## Approach and alternatives

Link GitHub issue 254 and the ownership plan. Reuse existing ambiguity vocabulary. Use current public reproducers to distinguish failing behavior from reports awaiting closure. Keep this change prose-only.

- Document the existing ownership policy in AGENTS.md and track diagnostic behavior in #254. Select syntax only after demonstrating a lifetime decision that needs user intent.

## Scope and documentation

AGENTS.md records automatic reclamation, when an explicit declaration is warranted, and where the ownership defect is tracked. This plan records upstream triage and leaves issue state to confirmation of each closure criterion.

## Verification

- Baseline 5fcd8119b. Verify local and GitHub links, run the exact issue reproducers where applicable, and review the documentation diff before pushing.

## Results and evidence

At `5fcd8119b`, quick, full and conformance passed locally. The runtime
suite passed all 44 rows, with 26 Briev wins in 42 timed comparisons.
See the [runtime table](../../benchmarks/results/2026-12-14-strict-native-runtime.md).
GitHub listed no open PRs.

## Native correctness queue

1. [#252](https://github.com/Randozart/briev-lang/issues/252) reports that
   a nonliteral width on `Load#` or `Store#` silently selects eight bytes.
   Establish the width contract, diagnose unsupported widths and validate
   AST/HIR parity.
2. [#253](https://github.com/Randozart/briev-lang/issues/253) reproduced on
   current main. LLVM rejects a fixed-size array parameter passed by value
   and then used as a pointer. Trace the argument representation across call,
   signature and indexing. Check both emitters and downstream callers.
3. [#254](https://github.com/Randozart/briev-lang/issues/254) tracks the
   152-byte loss at managed exit and the ownership diagnostic policy. Use
   the [process-global ownership plan](2026-12-14-225220-process-global-ownership.md).
   [#232](https://github.com/Randozart/briev-lang/issues/232) concerns repeated
   JSON allocations during execution. Recheck its live-heap bound separately.

## Reports to reconcile

- The original reproducers for [#226](https://github.com/Randozart/briev-lang/issues/226),
  [#231](https://github.com/Randozart/briev-lang/issues/231) and
  [#239](https://github.com/Randozart/briev-lang/issues/239) built and printed
  `r 3000000`, `37` and `d5=0`, respectively, on Linux x86-64.
- The [#248](https://github.com/Randozart/briev-lang/issues/248) reproducer
  emitted PTX and runner C with forced acceleration. Device execution is
  unverified. [#240](https://github.com/Randozart/briev-lang/issues/240) has
  a landed host-only diagnostic fix in `98032ce7e`. Recheck Count# inside a
  selected PTX kernel before treating that broader report as resolved.
- [#243](https://github.com/Randozart/briev-lang/issues/243) has the release
  prebuild on main and the quick gate passed after a clean release build.
  The historical [#242](https://github.com/Randozart/briev-lang/issues/242)
  failures need a row-by-row check against the passing full workspace gate.
- [#241](https://github.com/Randozart/briev-lang/issues/241) is closed after
  the reader alignment correction. The older Mac build and static library
  feature reports, [#4](https://github.com/Randozart/briev-lang/issues/4) and
  [#2](https://github.com/Randozart/briev-lang/issues/2), need platform and
  export-mode checks against their original requests.

## Change history

- 2026-12-14T23:37:25+01:00 — Plan created before implementation.
