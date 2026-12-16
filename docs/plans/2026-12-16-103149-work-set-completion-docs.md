# Document completion of parallel work sets

Created 2026-12-16T10:31:49+01:00 (Europe/Amsterdam). Baseline 1b2dea6d5.

Record the proposed structured completion of a runtime-sized work set and
the agreed strided slice shape in the language decision record. Link the
proposal from the SPEC's iteration section as planned work. Clarify
reactive joins in the concurrency architecture using ordinary node guards.

Keep a call such as `publish(dst)` an ordinary use of the result. A separate
publication construct would add a second completion boundary to the proposed
loop. Preserve freedom to elide synchronization when equivalent, and make
the implementation limits and unresolved index, filter, and control-flow
questions explicit. No parser or runtime changes.

Verify the Markdown links and diff. Proposed snippets illustrate semantics
and are labeled as such. Existing slice syntax remains documented in the
[slicing architecture](../architecture/slicing.md).

Related [execution plan](2026-12-16-093816-open-issue-execution.md).
