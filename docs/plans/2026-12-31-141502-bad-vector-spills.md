---
schema: "codex-work-plan/v1"
created_at: "2026-12-31T14:15:02+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "91693d9afa87b697d6c6603186053a73f5c3ba9a"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-31-123929-bad-vector-allocation.md"]
---

# bad-vector-spills

## Purpose

Extend 91693d9af. Avoid whole-run memory fallback for excess vector pressure and independent scalar work.

## Approach and alternatives

Use bounded, aligned leaf stack slots for evicted values and reload only on use. Preserve ordered scalar operations after the leaf when no packed pointer can depend on them. Keep barriers for memory, calls, control and uncertain address dependencies.

- A global allocator would require new call and join contracts. Keep the existing safe fallback past the local budget.

## Scope and documentation

Linux x86_64 and AArch64 packed selector and ledger, tests, SPEC, roadmap, architecture and tutorial. Retain shared target and local preview for ongoing use. Evidence in private stage23.

## Verification

- Disprove via wrong lanes, changed pointer semantics, stack imbalance, invalid input accepted or needless full fallback. Check native and QEMU, protected pages, Cargo build, allocator and six integration suites including ignored, conformance, clippy, Praetor delta, gate.sh quick, IR, matrix, wasm, browser, local site, grammar, links and secrets.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-31T14:15:02+01:00 — Plan created before implementation.

- 2026-12-31T14:18:47+01:00 — Initial final-use heuristic spilled the accumulator before its next read. Switched to furthest next read and added a regression check. All 18 focused tests and nine debug comparison runs passed. Spill budget 1024 bytes plus SysV alignment padding. Final verification uses the unchanged repository gates and private stage23 logs.
