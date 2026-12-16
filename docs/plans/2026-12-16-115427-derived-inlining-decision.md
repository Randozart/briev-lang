# Derive leaf inlining from ownership and effects (#277)

Created 2026-12-16T11:54:27+01:00 (Europe/Amsterdam).

Record the decision to pursue a correct default before adding explicit
inlining syntax. The linked repro showed the compiler invented an
allocation for PtrAdd# and marked the small accessor noinline. A
source-level override would require the author to understand and bypass
that implementation detail. Preserve genuine ownership barriers.

Update the architecture decision record. Verify Markdown and diff.
Compiler work and the required matched performance comparison remain
tracked in the [execution plan](2026-12-16-093816-open-issue-execution.md).
