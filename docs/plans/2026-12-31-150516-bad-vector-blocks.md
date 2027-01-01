---
schema: "codex-work-plan/v1"
created_at: "2026-12-31T15:05:16+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "f060047196d4c933e503c767f1bc5562b67fb4f9"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-31-144832-bad-vector-flow.md"]
---

# bad-vector-blocks

## Purpose

At f06004719 every packed operation across flow is a separate call and excess pressure puts all names in memory. Reduce calls and keep selected values resident.

## Approach and alternatives

Fuse adjacent packed lines up to the address ABI limit. Track reads before local writes. Give overflow names stable private slots across edges and use scratch registers for reloads and destructive outputs. Keep scalar and control boundaries.

- A leaf stack slot expires on return. Use bounded private storage under the existing single-thread nonrecursive script contract instead of extending the caller frame ABI.

## Scope and documentation

Linux x86_64 and AArch64 selector, tests, ledger, architecture, SPEC, tutorial, roadmap. Retain shared build and preview. Private stage25 logs.

## Verification

- Disprove via wrong lanes, skipped checks, pointer alias, needless full fallback, extra calls or inconsistent loop homes. Native and QEMU, protected pages, Cargo build, allocator, six integration suites including ignored, conformance, clippy, Praetor delta, gate.sh quick, IR, matrix, wasm, browser, local site, grammar, links and secrets.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-31T15:05:16+01:00 — Plan created before implementation.

- 2026-12-31T15:09:42+01:00 — 21 focused tests passed including 19 changing snapshots across two iterations at each width, alias and address limit, early reads and call fallback. Vector-loop uses three calls versus four previously on SIMD targets. Selector ranks names by static read count and caps cross-edge storage at 1 KiB. Private stage25 evidence.
