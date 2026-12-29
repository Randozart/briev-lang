---
schema: "codex-work-plan/v1"
created_at: "2026-12-29T16:16:57+01:00"
timezone: "Europe/Amsterdam"
status: "implemented"
baseline_commit: "3adbcf3c6eee591461697ba25891ed0f4103db4a"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-29-153652-checked-dispatch.md"]
---

# borrowed-member-dispatch

## Purpose

Preserve checked HIR call identity inside cell transactions and definitions.

## Approach and alternatives

Borrow original bodies in a shared member checker. Preserve definition mode, ports, slots, owner attribution and existing rationale. A safe call still rejected or an unsafe alias accepted falsifies the change.

- Cloning or matching source spans loses occurrence identity. Keep truly dynamic calls conservative.

## Scope and documentation

Typechecker, pointer tests, BUGS, roadmap and HIR architecture. No language or ABI changes.

## Verification

- Red/green cell and dynamic controls, pointer integration, cargo build, quick, conformance, full, Praetor deltas, link and frozen checks in ~/.cache/briev-cells-3adbcf3c6.

## Results and evidence

On the baseline both member kinds reported overlapping writes for the
reader (red and redtxn3). The transaction probe uses a nontrivial contract
to isolate the alias diagnostic. All 50 pointer tests passed after the
change (focus), including the writer controls and indirect-call cases.
DeepSeek V4.1 Flash reviewed the borrowing strategy and owner attribution.
The shared checker consumes each member context once, keeping the prior
definition mode for each kind and transaction-first traversal for cells.
The trait default still uses its bound Self context. This does not resolve
unknown callback targets or grant new region proofs.

Final commands are cargo build, bash scripts/gate.sh quick,
cargo nextest run -p briev-compiler --lib -E 'test(~conformance_sweep)' --no-tests fail,
bash scripts/gate.sh full, Praetor directory comparisons and offline Lychee.
Logs and staged input hashes live in the directory above.

## Change history

- 2026-12-29T16:16:57+01:00 — Plan created before implementation.
- 2026-12-29T16:21:00+01:00 — Praetor flagged the first helper's six
  parameters. Stopped the build and replaced independent fields and a
  Boolean with a borrowed member kind, preserving trait default mode.
  All 50 cases passed again (finalfocus). Typechecker findings remained
  at 65, with the outer checker's reported loop depth down from 3 to 2.
