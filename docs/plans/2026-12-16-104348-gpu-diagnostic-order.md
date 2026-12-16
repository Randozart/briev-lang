# Stable GPU coalescing diagnostic order (#272)

Created 2026-12-16T10:43:48+01:00 (Europe/Amsterdam). Baseline 92060a42c.

The AST and HIR coalescing passes can report identical G002 diagnostics in
different orders. The native debug build compares the raw vectors and can
panic before reporting GPU eligibility. The previous probe reproduced this
with two non-affine fields and showed the release control emitted matching
SPIR-V from both paths.

Order the AST per-field G002 reports as HIR already does. Preserve
each diagnostic and the raw equality assertion. Sorting in the assertion
would permit unstable output. This change leaves partition and address
proofs to the remaining #272 work and changes no kernel emission rule.

Verify raw AST/HIR equality on multiple field diagnostics, assert which
fields were examined, and demonstrate the test failure on the baseline
using its unsorted map. Build the original debug reproducer and check
the generated SPIR-V with spirv-val. Run the required quick gate, compiler
conformance sweep, build, and Praetor for affected source directories.
Document the failure in BUGS.md and retain the pass's ordering rationale.
Keep evidence in /tmp/briev-gpu-diagnostic-order.

The baseline regression failed because AST emitted `second` before
`first` and HIR emitted `first` before `second`. The updated test
compares full diagnostic vectors and requires both fields in order.

Related [execution plan](2026-12-16-093816-open-issue-execution.md).
