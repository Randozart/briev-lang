---
schema: "codex-work-plan/v1"
created_at: "2026-12-28T15:24:03+01:00"
timezone: "Europe/Amsterdam"
status: "implemented"
baseline_commit: "5d328bcfc4e8bbae4e44aabe2f6470df6e836e3a"
supersedes: []
superseded_by: []
related: ["2026-12-28-131504-bad-shift-products.md", "2026-12-28-102317-bad-portable-branches.md"]
---

# bad-scratch-policy

## Purpose

Protect hidden target temporaries and expose explicit BAD scratch policy

## Approach and alternatives

Use registry metadata and expanded operand liveness to choose safe temporaries or reject an unsafe expansion

Use the distinct destination for quotient intermediates, otherwise select from the same pool as immediates. Fixed t0 and x9 clobbers lose live data. An input overwritten before its last read, a live successor clobber or an out-of-policy allocation falsifies the design.

## Scope and documentation

Standalone bad CLI and core lowering, registry recipes, tests, ledger, SPEC, BUGS and dialect notes. Restrict explicit reservations to the target scratch pair. Raw assembly, hardware fixed effects and symbolic frame spills have separate contracts.

## Verification

- Run target assembly, CLI policy, liveness, ledger, conformance, IR, build, quick and diagnostic checks.

## Results and evidence

190 BAD tests passed. Rebuilt the release compiler after the FP edits and regenerated the ledger to resolve a stale documentation check. All ten integration tests passed. QEMU executed 146 AArch64 cases, 58 RV64 cases and 142 Thumb cases (Cortex-A15 user mode, also assembled for Cortex-M3). Sixteen exhausted remainder cases were rejected. Native x86-64 checked 24 sign edits including NaN payloads and both zero signs. No device claim.

## Change history

- 2026-12-28T15:24:03+01:00 — Plan created before implementation.
- 2026-12-28T15:32:10+01:00 — Extend the audit to RV64 writecr and x86 unary FP. The old fneg zeroed its tied input and fabs parsed the sign-bit constant as operand 63. Route sign-bit edits through a checked temporary and test exact payloads. Retire W4 because it predicts obsolete fixed pool clobbers. Record remaining syscall, port I/O and ordered FP ties for separate audit.
- 2026-12-28T15:42:04+01:00 — Finalized the CLI, allocator, diagnostics, SPEC and ledger. Explicit reservations narrow the configured pool without overriding successor liveness.
