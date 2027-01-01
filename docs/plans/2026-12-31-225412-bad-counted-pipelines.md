---
schema: "codex-work-plan/v1"
created_at: "2026-12-31T22:54:12+01:00"
timezone: "Europe/Amsterdam"
status: "active"
baseline_commit: "cfbee99a911da88814b056efa153f8ac03e42cfc"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-31-213505-bad-scalar-pipelines.md"]
---

# bad-counted-pipelines

## Purpose

Extend BAD-009 to counted 32-bit lane pipelines on three Linux targets.

## Approach and alternatives

Specify the extent and alias contract first. Lower to one private leaf with ordered lane evaluation, broadcast snapshots and checked count. Use four-lane groups only where overlap permits, plus scalar tails. Keep the six-register portable call boundary explicit.

- Whole-array intermediate passes can observe different values under aliasing and consume extra storage. Leave masked operations separate until inactive-lane suppression is guaranteed.

## Scope and documentation

Linux script parser, packed lowering, ledger, SPEC, architecture, Learn Briev, example, roadmap and integration tests. Retain shared target and local preview for reuse.

## Verification

- Disprove with forward overlap on a later operand, wrapping, invalid extents, zero, guarded tails, native and QEMU differential tests. Build, quick, conformance, cross-target integration, IR, matrix, wasm, browser, local site, links, Clippy and Praetor. Private evidence under stage33.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-31T22:54:12+01:00 — Plan created before implementation.

- 2026-12-31T22:59:18+01:00 — SPEC written before lowering. Baseline rejected [position]. Initial AArch64 run returned 26 due to the post-indexed load, corrected before final validation. 30 focused tests and per-target guard/alias checks passed. Final commands in private stage33 run, gates.sh, kernel, check, lanecheck and site/run, plus offline links, grammar, secret and Praetor scans.
