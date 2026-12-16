# Sync group resource effects (#273)

Created 2026-12-16T09:56:51+01:00 (Europe/Amsterdam). Baseline `f500148d4`.

Preserve the full effect summary of a node wrapped by `sync<group>` so
the thread gate can reject overlapping writes before native emission.
The baseline accepted two coactive wrapped writers to one global and
rejected the same bodies without the wrapper.

Unwrap the scheduling annotation in callable discovery and derive resource
call edges from those same bodies using the shared AST visitor. Keep the existing
propagation and conflict rules. This corrects the shared pre-emission
analysis used regardless of the native emitter. Changing native group
scheduling here would combine two independent issues. Leave the existing
ordered-dispatch restrictions in place.

Check a transitive write and a disjoint positive control. Confirm the
original compiler fails the focused regression, then run compiler build,
quick gate, complementary conformance, and Praetor on changed directories.
Record a compiler defect in BUGS.md and cross-reference the concurrency
architecture if the scope changes. Preserve existing wrapper comments.

Related [execution plan](2026-12-16-093816-open-issue-execution.md).

The original compiler's new transitive regression failed with zero errors
for two writers. The positive control writes separate globals. DeepSeek
suggested a separate observable-call control, now covered by two `Print#`
calls. The evidence logs use `/tmp/briev-sync-group-*`.
