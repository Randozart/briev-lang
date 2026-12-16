# Native task cancellation ABI (#298)

Created 2026-12-16T13:04:05+01:00 (Europe/Amsterdam). Baseline 061d5a1b4.

DeepSeek's native review identified the missing scheduler operand.
Share cancellation lowering across AST and HIR and pass the same
scheduler address used by spawn and await, alongside the task handle.
Preserve strategy-aware freeing of ordinary values and the runtime ABI.
Terminate the demonstration explicitly after the awaited task finishes.

The baseline compiler rejects the call for having one operand where the
callee has two. Run the demonstration on both emission paths and verify
the original output and exit status, then remove the cancellation as a
control and observe the victim. Check generated IR, run quick and
conformance, build, and check Praetor for affected source directories.
Record the bug in BUGS.md and keep the sample's ownership comments.
