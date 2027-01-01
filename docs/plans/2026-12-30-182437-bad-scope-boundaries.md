---
schema: "codex-work-plan/v1"
created_at: "2026-12-30T18:24:37+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "e34094ed6df6db1f17eb5d900c2fe7d729357a36"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-30-180636-bad-script-loops.md"]
---

# bad-scope-boundaries

## Purpose

CORE-04e scoped placement across entry control flow and private helper boundaries

## Approach and alternatives

Project restored rules onto each outgoing edge while staging current values in existing join homes. Check lexical ancestry by scope identity. Snapshot caller pins before helper expansion and capture returns before restoration. Reserve helper pin locations and save physical callee registers in leaves.

Use conservative register exclusion for helper pins instead of merging overlapping nested ranges. Reject wrong results, lost caller state or an accepted jump into a sibling scope.

## Scope and documentation

Entry flow and placement, private definitions and calls, SPEC section 20, dialect guide, Learn, sample, grammar checks, tests and roadmap. Non-leaf machine calls remain separate.

## Verification

- Test nested scope exits, fallthrough, loops, illegal entries, inline aliases, repeated calls, callee saves and errors on Linux x86-64, AArch64 and RV64. Run focused, quick, conformance, clippy, Praetor, IR, matrix, web, links and secret checks.

## Results and evidence

Clean e34094ed6 baseline. DeepSeek Flash reviewed scope identity, snapshots and alias tests. Evidence in private stage10.

## Change history

- 2026-12-30T18:24:37+01:00 — Plan created before implementation.

- 2026-12-30T18:28:55+01:00 — Scoped jumps project destination rules, including nested exits. Helper pins conservatively reserve locations for the enclosing body. Explicit leaf saves preserve callee registers. Focused 23 scalar tests passed during development. Final private stage10 evidence via run, kernel, gates.sh, end with guards.py, grammar, comparative Praetor and hygiene.
