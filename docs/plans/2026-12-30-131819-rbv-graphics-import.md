---
schema: "codex-work-plan/v1"
created_at: "2026-12-30T13:18:19+01:00"
timezone: "Europe/Amsterdam"
status: "active"
baseline_commit: "52a0007a0ffb1e898f64235fde7826639237eb47"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-30-124609-graphics-host-descriptor.md"]
---

# rbv-graphics-import

## Purpose

G7.3 on 52a0007a0. Import selected ABV draws from an RBV root and package offline.

## Approach and alternatives

Resolve relative selective imports in the shared parsed frontend. Reuse build binding flags for build and check. Compile fresh bundles in memory and project local program constructors through the standard WebGL ABI.

- Guessing rates from types conflates model and projection matrices. Text substitution bypasses import identity and quoting. Typed bind syntax waits for G7.4.

## Scope and documentation

Frontend, build/check CLI, WebGL compiler, offline browser and CLI tests, architecture and roadmap. Preserve native module aliases and dynamic API.

## Verification

- Reject missing or ambiguous rates, cycles, duplicate entries and names. Rebuild changed transitive helpers and verify offline pixels without sidecars. Graphics and native import tests, quick, sweep, builds, Praetor, device suites, IR and matrix, source-bound verification and status in sibling g73. Stale pixels or mismatched check/build disprove the approach.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-30T13:18:19+01:00 — Plan created before implementation.

- 2026-12-30T13:25:44+01:00 — G7.3 projects a program constructor with the descriptor embedded in the binding JSON. The CLI and split tests passed after explicitly selecting --split for separate WASM inspection. Offline HTML replay observed a transitive helper change. Native GPU import replay also passed. Main has advanced to 791e22633. If clear, integrate in this worktree and validate the combined tree before fast-forwarding main. Keep evidence in sibling g73.
