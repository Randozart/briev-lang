---
schema: "codex-work-plan/v1"
created_at: "2026-12-15T22:26:36+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "b495338d39019f43fbeb279078ad5d22f026a7b6"
supersedes: []
superseded_by: []
related: []
---

# cross-worker-stable-guards

## Purpose

Close the unsound guard-disjointness shortcut from issue #261 and admit conjunctive exclusions whose values are stable over worker dispatch.

## Approach and alternatives

Use the frontend resource summary and require proven stable guard expressions before applying the existing contradiction rules to their conjunction leaves. Reject a guard read that overlaps another worker body write before trying exclusivity. Keep runtime scheduling unchanged. A shared guard snapshot would change eligibility timing and add per-round coordination.

## Scope and documentation

Frontend worker gate, worker-affinity contract in SPEC §12.1a and BUGS.

## Verification

- Record baseline acceptance of the cross-worker phase transition. Add negative controls for mutable guard reads and third-worker changes, and a positive stable conjunction control. Check pinned LLVM output, quick and complementary conformance, build, Praetor, HIR parity and deterministic emission.

## Results and evidence

The current release baseline accepted the mutable phase transition. The focused gate tests covered a stable conjunction, a racing guard read, and invalidation by another node. Local VITRIOL reviewed the guard sampling and the third-node case.

Final verification logs are in `/tmp/briev-entry-259.pagY1Z/`. The quick and
complementary conformance gates use the frozen final checkout.

## Change history

- 2026-12-15T22:26:36+01:00 — Plan created before implementation.
