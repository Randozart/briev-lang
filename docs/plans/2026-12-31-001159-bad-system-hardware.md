---
schema: "codex-work-plan/v1"
created_at: "2026-12-31T00:11:59+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "05df1b5022b023b61f17ee633e2dbfc9f366a90f"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-30-232701-bad-assets-addressing.md"]
---

# bad-system-hardware

## Purpose

Extend DATA-01 at 05df1b502 with Linux process, scheduling, monotonic clock and hardware barrier primitives.

## Approach and alternatives

Compose explicit script imports. Share ABI wrappers and configured syscall numbers. Expand a void fence intrinsic in place with the existing ISA row.

- A clock ticks abstraction could conflate CPU cycles and elapsed time. Use kernel timespec output and signed status. Keep device-specific caches and counters separate.

## Scope and documentation

Linux x86_64, AArch64 and RV64. Update SPEC, architecture, Learn, example, roadmap, grammar and ledger as affected. Reuse shared target and local preview. Private stage17 verification logs.

## Verification

- Disprove with wrong return values, invalid direct clock buffers, missing or duplicated barriers, live value loss, unsupported profiles, strict import regressions. Run native and QEMU, integration, allocator, conformance, clippy, Praetor delta, quick, IR, matrix, wasm, site, grammar, links and secrets.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-31T00:11:59+01:00 — Plan created before implementation.

- 2026-12-31T00:14:58+01:00 — Implemented std.system and std.hardware as opt-in compiler library imports. Confirmed Linux syscall IDs against local asm and asm-generic headers. All nine focused tests and both tutorial snippets plus clock.bad passed on native x86_64 and QEMU AArch64 and RV64. Final logs in private stage17 using run, gates.sh, kernel, end and manual runners. No claim about physical ordering or scheduler fairness.
