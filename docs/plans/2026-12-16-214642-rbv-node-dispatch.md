---
schema: "codex-work-plan/v1"
created_at: "2026-12-16T21:46:42+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "2ff7ee277745e3ab4e845aeeb3108a1f453e57c0"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-14-114651-record-rbv-reactive-node-bugs.md"]
---

# rbv-node-dispatch

## Purpose

Restore member node firing and qualified mounted fields for the thermal monitor.

## Approach and alternatives

Preserve reactive identity during expansion and resolve mounted fields before backend emission. Test both original reproducers and browser state updates.

- Explicit transaction calls duplicate guards and miss other writes. Reject if idle nodes run unguarded or mounts share state.

## Scope and documentation

RBV compiler, regression fixtures, thermal monitor, BUGS and architecture. Preserve SPEC and concurrent changes.

## Verification

- Chromium click, threshold, cooling and acknowledgement. Run quick, conformance, cargo build, Praetor and targeted tests. Evidence ~/.cache/briev-sensor-recheck.

## Results and evidence

The original member and top-level reproducers passed in Chromium after correcting both mount expansion and frame dispatch. Final checks in an isolated worktree include cargo test --test rbv_nodes, the compiler quick gate, conformance, full IR determinism, toolchain matrix and changed-directory Praetor comparisons.

## Change history

- 2026-12-16T21:46:42+01:00 — Plan created before implementation.

### 2026-12-16 22:18 CET — Standalone WASM correction

The first quick run failed two existing standalone webstack tests for
folded i32 counters and SSA boolean branches. Select frame scheduling from
actual DOM bindings instead of the wasm target. Keep the tests unchanged
and rerun all gates. Scope now includes the web codegen caller and context.
