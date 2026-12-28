---
schema: "codex-work-plan/v1"
created_at: "2026-12-28T16:07:22+01:00"
timezone: "Europe/Amsterdam"
status: "implemented"
baseline_commit: "bac0e1b4a35723208b8f609f53a3d6ee91c1e770"
supersedes: []
superseded_by: []
related: ["2026-12-28-123030-hir-pointee-writes.md"]
---

# hir-local-pointer-lifetime

## Purpose

Follow direct pointer copies and safely reestablish facts after the last nonescaping alias dies.

## Approach and alternatives

Use declaration identity and conservative use classification. Separate pointee effects from binding writes. Reject if a live copy, reassignment, opaque escape, contract or backedge can preserve a stale proof.

Keep public effects conservative. Never equate a write to a copied binding with a write through it. Restrict recovery to verified straight-line local borrows and fresh overwrites. Whole-function escape is the fallback where control flow or hidden retention prevents proof.

## Scope and documentation

Update src/hir/fact_layer.rs and its proof rationale, the HIR authority guide, roadmap and bug ledger. No language, storage or public LLVM contract change. Evidence in private wave cache with life prefix.

## Verification

- Baseline disproof, focused HIR regressions and native probe, build, quick, complementary conformance, full, Praetor over src/hir, links and roadmap.

## Results and evidence

Both baseline HIR probes failed. A local copy store lost an unrelated argument range, and reading the last copy before a fresh overwrite failed to establish the new literal range. DeepSeek V4.1 Flash workers proposed local origin tracking, conservative last-use criteria, test cases and a rebind challenge. The existing fixed point already checks parameter rebinding. A new control also exercises that condition with copied actuals.

The first run still lost the overwrite fact because ordinary definitions lower omitted contracts to literal true predicates. The revised check accepts those and excludes watchdogs. The next run passed 31 HIR cases and 18 pointer integrations. A further control covers simultaneous last reads of two roots. The original debug probe rejected returning old + x. Require native output 94 for the corrected probe and 93 for its control. No speed claim.

Final checks use cargo build, the focused nextest selection, bash scripts/gate.sh quick, the AGENTS complementary conformance selection, bash scripts/gate.sh full and offline fragment checks. Private logs use life prefixes. Compare against Praetor counts of 149 in HIR, 389 in analysis and zero in tests. See [authority](../architecture/hir-authority.md#local-copies-and-last-use) and [roadmap](../ROADMAP.md).

## Change history

- 2026-12-28T16:07:22+01:00 — Plan created before implementation.

## 16:11 Amsterdam amendment

The native probe rejected returning the sum of an integer dereference and a fresh integer with a dangling pointer diagnostic. Returning only the overwritten integer yielded 93 in the combined fixture. Investigate src/analysis/pointer_safety.rs and tests/pointer_slice_mutation.rs. Keep raw address casts and pointer-bearing reads tainted. Do not waive return checks based on result type alone. Verify both probes, existing escape rejection and compare Praetor on changed directories.
