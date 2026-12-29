---
schema: "codex-work-plan/v1"
created_at: "2026-12-29T15:36:52+01:00"
timezone: "Europe/Amsterdam"
status: "implemented"
baseline_commit: "d6607519383c8d4214c4e1234d8f625208edad5a"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-29-143423-hir-callable-effects.md"]
---

# checked-dispatch

## Purpose

Carry checked receiver selection and indirect callable effects through pre-guard HIR.

## Approach and alternatives

Project successful typechecker dispatch onto call NodeIds for the same immutable revision. Select a member only when owner, signature and receiver convention agree. Track function-value parameters independently of free functions. Falsify with wrong-owner writes, a missed callback alias or an unsafe scalar discharge.

- Last-by-name is unsafe. The public namespace forbids overloading, so keep unresolved duplicate declarations conservative and avoid inventing a language rule.

## Scope and documentation

Typechecker, pre-guard lowering, pointer summaries and tests. Preserve existing wrapper and guard rationale. Update HIR architecture, roadmap and BUGS. No grammar change.

## Verification

- Baseline red probes for inferred receivers and indirect writes, positive controls, focused tests, Praetor deltas, build, quick, conformance, full, links and frozen checksums. Logs ~/.cache/briev-selected-d66075193.

## Results and evidence

The baseline rejected both safe inferred calls and accepted a callback
writing through duplicate actuals (red). The first implementation missed
reads through a local callback copy (p1 and p2). Read the initializer's
version directly from the live analysis before the final use map exists.
All 49 pointer integration tests passed (p4), including forwarding,
read-only inputs, argument counts, return provenance and overlap controls.
The region walker now refuses shadowed direct-call proofs. Cloned source
and dynamic targets remain conservative. See the [architecture](../architecture/hir-authority.md).

Final checks use cargo build, bash scripts/gate.sh quick, cargo nextest run
-p briev-compiler --lib -E 'test(~conformance_sweep)' --no-tests fail,
bash scripts/gate.sh full, Praetor directory deltas and offline Lychee.
Keep logs and frozen checksums in the external directory above.

## Change history

- 2026-12-29T15:36:52+01:00 — Plan created before implementation.
