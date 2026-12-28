---
schema: "codex-work-plan/v1"
created_at: "2026-12-28T16:29:51+01:00"
timezone: "Europe/Amsterdam"
status: "implemented"
baseline_commit: "bac0e1b4a35723208b8f609f53a3d6ee91c1e770"
supersedes: []
superseded_by: []
related: ["2026-12-28-152403-bad-scratch-policy.md", "2026-12-19-190939-bad-low-level-coverage.md"]
---

# bad-parallel-inputs

## Purpose

Finish BAD-002 parallel copies, floating ties and SIMD inventory

## Approach and alternatives

Audit registry recipes and schedule fixed input moves before destructive writes with explicit cycle handling

Schedule ABI copies by read dependencies, using the number register only after its old value is consumed. Mixed byte and word cycles need a width-specific exchange. For SSE2 preserve operand order by saving the left low lane in the overwritten destination high lane and restoring the left after arithmetic. Blind commutation can change NaN selection. Reject the design on any wrong snapshot, extra clobber outside declared registers, payload mismatch, or unassemblable form.

## Scope and documentation

BAD registry, lowering, focused tests, BUGS, SPEC, dialect and portability ledger. Audit SIMD coverage without adding a vector ISA. Keep raw target blocks opaque. Validate native x86, QEMU AArch64 and RV64, and inspect port instructions without executing privileged operations.

## Verification

- Execute native/QEMU permutations and FP payload probes, assemble I/O, verify ledger, conformance, IR, build, quick, full, diagnostics.

## Results and evidence

The bac0e1b4a baseline failed 337 of 724 differential probes. The new release passed all 724 under --scratch=none. Native x86-64 and QEMU AArch64 and RV64 checked 125 syscall register snapshots per target. Native x86-64 checked 25 port setup snapshots and 324 SSE2 result and source bit patterns. Snapshot probes replaced only the terminal syscall or output instruction. The original port assembly assembled separately. No privileged I/O or device qualification claimed. All 194 BAD backend tests passed.

## Change history

- 2026-12-28T16:29:51+01:00 — Plan created before implementation.
- 2026-12-28T16:44:18+01:00 — DeepSeek 4.1 Flash independently reviewed ABI dependencies, FP source order and SIMD scope. Chose the destination high lane over a general register for the saved low double. The current portable registry has scalar doubles and thread coordinates, with packed vectors deferred.
