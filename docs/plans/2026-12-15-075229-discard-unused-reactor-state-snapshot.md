---
schema: "codex-work-plan/v1"
created_at: "2026-12-15T07:52:29+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "0dae328bcd0d2b1dba33c0d076cea94eeaa1066a"
supersedes: []
superseded_by: []
related: []
---

# discard-unused-reactor-state-snapshot

## Purpose

Complete #256 for safe-mode threaded native executables

## Approach and alternatives

Remove the reactor snapshot allocation and copy after confirming the emitted pointer has no reads. The copy has a private destination and the source read is nonvolatile. Pre-edit IR omission must preserve the observable result under the same link settings.

- Static placement would keep a redundant copy on every tick. Removing the unused destination avoids the allocation and the copy at all optimization levels.

## Scope and documentation

Update the shared reactor entry emitter and native global-state regressions. Record the snapshot finding in BUGS and the LLVM memory architecture notes.

## Verification

- The 16 MiB thread-pinned source fails on an 8 MiB stack at the current commit in safe mode. After repair its result is 2097188 and the linked binary exits 0. Exercise both emitters and the existing thread tests, then run repository gates.

## Results and evidence

The pinned 16 MiB fixture faulted at an 8 MiB stack budget. Removing just the unused snapshot instructions from the existing LLVM IR and relinking at -O0 returned 2097188 under the same limit.

## Change history

- 2026-12-15T07:52:29+01:00 — Plan created before implementation.
