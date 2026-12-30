---
schema: "codex-work-plan/v1"
created_at: "2026-12-30T09:55:10+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "7a2988a6945071e9e28173586fcf7179c846ce52"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-30-091950-typed-graphics-host.md"]
---

# checked-uniforms

## Purpose

G7.0 and G7.1. Stage host interface contract and ship explicit grouped WebGL uniform writes on 7a2988a69.

## Approach and alternatives

Program-owned pending snapshots, explicit staging and commit or discard. Fail closed on partial device writes, acknowledge together. Preserve immediate calls.

- Automatic batching broke camera retry in fault trials. One late poll can clear before detecting failure.

## Scope and documentation

SPEC 9.9, graphics docs, V2, webgl.js and webgl.bv plus browser fixtures. No syntax change.

## Verification

- Exercise real RBV and both renderers, injected errors and recovery, loss, legacy host. Build, quick, sweep, determinism, Praetor, verification. No speed claim. Private logs in sibling impl directory.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-30T09:55:10+01:00 — Plan created before implementation.
- 2026-12-30T10:03:00+01:00 — Added the staged contract and dynamic snapshot protocol. Fault injection covered all three slots. Hardware produced 127 for 127.5, so the new hardware mode follows the existing graphics test's adjacent rounding rule. Software still requires 128. No change to immediate API behavior.
- Final evidence in the private sibling implementation directory. Run cargo build, release build, scripts/gate.sh quick, nextest conformance_sweep, ll_determinism_check.sh, toolchain_matrix.sh, Praetor, offline links, webgl_host.mjs on both renderers, graphics_webgl.mjs in all three modes and verified-development run/status against the baseline. A stale snapshot, partial acknowledgement or draw after failed chained commit would falsify this design.
