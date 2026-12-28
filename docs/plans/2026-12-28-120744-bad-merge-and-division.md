---
schema: "codex-work-plan/v1"
created_at: "2026-12-28T12:07:44+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "6314d4dc01c4527d4da56af8aa0bb5036f8f4f4a"
supersedes: []
superseded_by: []
related: []
---

# bad-merge-and-division

## Purpose

Land verified BAD work on main and prevent x86 signed division from consuming overwritten inputs.

## Approach and alternatives

Integrate main in scratch. Preserve both append-only run records. Use register roles and configured scratch choices to protect divisors.

Merge the verified branch in a clean integration checkout, preserving
both BUGS entries. The primary checkout contains an unrelated local
append to benchmarks/RUNS.md. Save that exact addition outside the tree,
use a path-specific stash if needed, and reapply it above the integrated
register without modifying or staging its contents. Leave fuzz untouched.
Verify original content before and after. Keep this plan for the next leg.

## Scope and documentation

Continue [BAD-002](2026-12-28-112803-bad-scratch-liveness.md).
The current x86 signed division and remainder templates overwrite rdx
with the sign extension and rax with the dividend before reading a
divisor there. Immediate templates overwrite rcx before reading a
dividend there. Prefer moving the dividend first for immediates and
protecting endangered operands only when necessary. Avoid hidden spills
and unconditional loss of another register. Update the registry, generated
ledger, bug log and architecture contract. Preserve hardware traps.
A wrong quotient or remainder for any legal overlap, an altered unrelated
live register or a newly hidden fault falsifies this design.

## Verification

Run cargo build and quick after integration. For compiler changes run
native alias matrices, focused tests and ledger sync, complementary
conformance sweep, quick, build, changed-directory Praetor comparisons,
full IR determinism and toolchain matrix. Store evidence outside the
checkout in the private divide directory. No GPU or shared IR edits.

## Change history

- 2026-12-28T12:07:44+01:00 — Created before integration and implementation.
- 2026-12-28 — Integrated 6314d4dc0 with ab64683ff as 4f5fc98da.
  The merged build, 5,076 quick tests and conformance passed. Verified
  main on origin and preserved the local run-register suffix and lockfile.
- 2026-12-28 — Two DeepSeek Flash briefs proposed divisor copies and
  crossed-register and trap cases. BAD has separate quotient and remainder
  operations. A dual-result shuffle is unnecessary. Use @protect-right
  on rows that consume their third operand after fixed writes. Select
  their immediate form on operand 3 only, and allow reuse of the late
  destination if it holds no input. This avoids extra register pressure
  without spilling. The immediate template retains its declared rcx clobber.
  Before/after native runs used six caller-saved registers as dividend,
  divisor and destination plus literal divisors, signed −23 and 5,
  equal inputs and four hardware exception checks. Failures dropped
  from 140 to zero across 508 cases. All 182 BAD tests passed. Keep the
  remaining high-product, shift and non-x86 fixed clobbers in BAD-002.
