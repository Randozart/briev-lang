# Integrate PR #355 with independent typed sequence measures

Created 2027-01-02T11:54:35+01:00 Europe/Amsterdam at 1f805baec. Follows
[heterogeneous measures](2027-01-02-091317-heterogeneous-sequence-effects.md)
and [signed order](2027-01-02-103624-wrapping-postconditions.md).

Merge 46035c802 for #347. Retain the per-binding checked types, distinct
text measures, positional helper requirements and signed overflow checks.
Adapt insertions, extractions and slices to current versions. Reject
stale alias claims, invalid bounds, inferred successful allocation or
unchecked loop assumptions. Probe the original fixture before merging,
then check new interactions and controls. Resolve both histories in
architecture notes and update roadmap without changing language semantics.

Verify CLI reports, focused body and verifier tests, explicit solver
tests, build warning and Praetor deltas, documentation links, quick,
conformance and full in ~/.cache/briev-355-1154 against the staged tree.

## 2027-01-02 12:03 CET · execution parity amendment

Before accepting proofs, run the same operations through the interpreter
and O3 native IR. The baseline returned 15 instead of 2 for an open slice,
aborted on destruction of a Boolean slice, and lost the interpreter binding
after a discarded pop. A count-only fix would miss payload and ownership
errors. Use stdlib-owned collection backing and the element stride, test
values across growth, removal and helper calls, and preserve the separate
state-column gather ABI. Update slicing architecture and BUGS. A wrong
value, invalid release or stale proof blocks integration.

## 2027-01-02 12:08 CET · integration evidence

At the parent revision all 27 original declarations were skipped. The
expanded report now contains 38 declarations, with 19 independent proofs,
two violations, two unresolved obligations and 15 refusals. The wrong
append replays as 1. The outside read, shadowed loop and inclusive empty
loop decline projection. The maximum half-open walk passes all phases.
Eleven interpreter and optimized native executions agreed after correcting
extraction and owned slice construction. Also run the durable payload and
growth regressions and repeat optimized execution on the frozen tree.

## 2027-01-02 12:29 CET · liveness correction

Quick failed 19 IR skeletons. Rooting the helper from every syntactic
slice added 152 IR lines to unrelated programs via stdlib string slices.
Keep the pins unchanged. As with cast lanes, use the existing emitted-call
liveness fixed point for this representation-specific dependency. Check
the helper exists on a growable slice and is absent on unrelated inputs.

## 2027-01-02 12:55 CET · width budget

Full ran 6,246 tests. Only the exact width census failed, observing 409
instead of 414 hardcoded widths in emit_expr.rs. Lower the budget to 409
after replacing the fixed gather ABI with target-width arguments. Repeat
the ratchet and required gates against the new index.
