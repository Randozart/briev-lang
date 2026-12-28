---
schema: "codex-work-plan/v1"
created_at: "2026-12-28T13:15:04+01:00"
timezone: "Europe/Amsterdam"
status: "implemented"
baseline_commit: "bb206d24150e1e6b2a75d29967551e5ef515a6e4"
supersedes: []
superseded_by: []
related: ["2026-12-28-120744-bad-merge-and-division.md", "2026-12-28-102317-bad-portable-branches.md"]
---

# bad-shift-products

## Purpose

Preserve x86 high-product inputs and variable count shifts under register overlap.

## Approach and alternatives

Use target row metadata to select operand order and stage late writes only when necessary.

Commuting high products avoids most temporary copies. Stage a conflicting shift output through the existing live-mask allocator. An extra count-first template would save a temporary in some ties at the cost of another form. Any wrong result, invalid assembly, or destruction of a live scratch in the matrix falsifies this approach.

## Scope and documentation

BAD-002 x86 fixed-register subset. Update ISA rows, registry, lowering, tests, ledger, dialect notes, SPEC and BUGS. Preserve the existing count range and declared clobbers. Other targets and public scratch modes follow separately.

## Verification

- Execute native differential matrix, backend tests, build, quick, conformance, IR, toolchain, ledger and Praetor.

## Results and evidence

The baseline failed 225 of 1,080 register cases. Native x86-64 execution passed all 1,470 register and literal cases after the fix and the prior 508 division checks. All 186 BAD tests passed. Assembly checks cover aliases, live and exhausted scratch, and immediate stores. The initial prototype confused the first store operand with a result. An explicit temporary role now distinguishes those paths.

## Change history

- 2026-12-28T13:15:04+01:00 — Plan created before implementation.
- 2026-12-28T13:31:16+01:00 — Matrix compilation exposed 12 cases where both temporaries are inputs. Allow a full, dead left input as a last resort for count shifts. The template begins with a self move in that case. Keep the count and any live value protected. Test the live counterexample.
- 2026-12-28T13:40:59+01:00 — Fast-forwarded to fd27fa41e for final qualification with the concurrent HIR and spatial changes. Rebuild and repeat the native matrices on this source.
- 2026-12-28T13:50:53+01:00 — Implemented the fixed-input rules and synchronized the ledger. A conflicting count tied to a destination may still require a temporary even when a count-first expansion could avoid one.
