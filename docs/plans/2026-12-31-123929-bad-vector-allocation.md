---
schema: "codex-work-plan/v1"
created_at: "2026-12-31T12:39:29+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "2f1f031cbd3561f7dd15a8b0ca60e8e0a955e88c"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-31-120139-bad-vector-values.md"]
---

# bad-vector-allocation

## Purpose

OPT-02 at 2f1f031cb. Remove intermediate memory transfers in straight-line named vector computations.

## Approach and alternatives

Derive bounded live ranges from packed operands within a closed run. Assign caller-saved XMM or NEON registers with last-use recycling and emit a private leaf sharing the existing scalar ABI. Keep original checked lowering when a proof fails.

- A global vector allocator needs cross-branch liveness and call spills. Existing storage is safe across boundaries. Avoid changing scalar allocation and runtime probes.

## Scope and documentation

Linux .bad script selector, ledger, docs, SPEC, tutorial, roadmap, native and emulated integration tests. Retain shared target and local preview for reuse. Private stage22 evidence.

## Verification

- Disprove by wrong lanes, overlap, destructive reuse, pressure, missed invalid input or no reduction in calls and slots. Cargo build, allocator, 6 integration suites with ignored, conformance, clippy, Praetor delta, gate.sh quick, IR determinism, matrix, WASM and browser, site, protected pages, grammar, links and secrets.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-31T12:39:29+01:00 — Plan created before implementation.

- 2026-12-31T12:44:24+01:00 — At stage22 the initial example reduced four calls and two vector slots to one call and zero slots on x86_64 and AArch64. Initial 17 focused tests and 66 protected-page cases passed. Added ledger inputs, pinned overlap and live pair tests before final freeze. Keep the existing fallback for split runs, modifiers, semicolons, excess addresses and pressure. Evidence stored privately under stage22.
