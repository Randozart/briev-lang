---
schema: "codex-work-plan/v1"
created_at: "2026-12-15T10:31:08+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "816b43ace791f7a0717bf626e1baf70d766812ec"
supersedes: []
superseded_by: []
related: []
---

# software-hold-paths-and-typed-storage

## Purpose

Specify maintained software hold assignments and prefer typed Briev reads and writes

## Approach and alternatives

Repair pairwise and nested guard overlap in the existing diagnostic. Use the existing shallow proof rules together with exact Boolean opposites. Specify startup and transition enforcement separately from the conflict checker.

- Leave shared satisfiability callers alone. Restrict exact Boolean normalization to a simple identifier guard so separate evaluations of effectful expressions are never assumed equal.

## Scope and documentation

Update SPEC sections 2.1, 3 and 9.4.2, the README and AGENTS guidance, and the software hold checker and regressions. Preserve lifecycle and electronics wording about observable effects and physical parts.

## Verification

- Old checker false-rejects mutually exclusive laws and nested guards, and misses a conflicting second law when the assignment agrees with the first. Pin those cases plus overlapping controls. Run focused hold tests, quick and complementary conformance, full before pushing shared analysis.

## Results and evidence

The old analyzer failed two new regressions. It rejected exclusive nested Boolean paths and misattributed the mode-specific write to a law-versus-law conflict. Baseline evidence is in /tmp/briev-hold-baseline.log. Final checks write to /tmp/briev-hold-validation.

Activation lowering and the complete write-path model remain open. The next slice must reason about updated guard operands, conditional joins, calls, and observations before accepting a transition or inserting a write. A steady-state polling node would allow an inconsistent state to become observable.

## Change history

- 2026-12-15T10:31:08+01:00 — Plan created before implementation.
