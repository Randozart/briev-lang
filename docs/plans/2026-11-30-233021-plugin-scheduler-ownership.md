---
schema: "codex-work-plan/v1"
created_at: "2026-11-30T23:30:21+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "3c0aeb0e5f090e40bd2ef320102143f3128416e2"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-11-30-222409-qualify-metropolitan-wasm-generator.md"]
---

# plugin-scheduler-ownership

## Purpose

Eliminate the mutable alias between an executing AST plugin and its scheduler, and record the plugin boundary hardening sequence.

## Approach and alternatives

Give each AST stage an owned snapshot of scheduled callbacks. Pass the manager by checked Rust reference to the stage-block evaluator. Collect forward registrations and removals and apply them only when the stage succeeds. Gate file-backed registration with the existing DiskRead capability.

- Mutating a shared vector in place remains invalid even if capacity is reserved. A safely owned callback snapshot plus scheduler-owned pending changes avoids aliasing and makes failure behavior explicit.

## Scope and documentation

Scheduler ownership and the file-backed registration path. Keep fixed phase order and stable priority, include committed and queued names in Stage.List, and preserve explicit CLI enable/disable filters. Record phase validation and transactional artifact publication as subsequent increments.

## Verification

- Exercise same-phase removal, later-phase registration and removal, disabled and explicitly enabled filters, failed-stage queue rollback, forward-only validation and denied reads. Run focused macro/plugin tests, compiler quick and conformance, builds, Praetor, LLVM determinism and the WASM generator integration.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-11-30T23:30:21+01:00 — Plan created before implementation.

## Hardening sequence

1. Establish scheduler ownership. The dispatcher takes a stable,
   priority-ordered snapshot of owned callbacks, then passes an exclusive
   borrow of the manager to the stage-block evaluator. Commit forward
   registrations and disables after a successful phase. Preserve explicit
   CLI filters. File-backed registration uses the disk-read capability.
2. Define what each phase can edit and which compiler facts an edit
   invalidates. Route early generated declarations through normal checks.
   For later stages, prefer read-only access and admit mutations through
   checks that cover the affected type, layout, proof and ABI obligations.
   Include a negative control for an edit that would leave stale facts.
3. Stage artifacts and publish after successful compilation. Unify asset
   publication and permission handling for generated files. Test that
   failed builds preserve earlier successful artifacts, and that retries
   and conflicting outputs behave deterministically. The current
   evaluator rolls back AST and VFS changes per block, while explicit
   persistent writes can survive failure.

Broad compile-time syntax and FFI signature work can use these boundaries
as they land. This increment commits scheduler requests only. Verified
mutation and transactional disk publication remain separate work.

## Scheduling contract

The current stage's roster and priority order stay fixed while its
callbacks execute. Registration still requires a strictly later stage.
A disable request applies to subsequent stages, including plugins
registered during that dispatch. The extension's default filter accepts
plugins registered by active stage blocks. An explicit CLI enable or
disable filter still constrains the resulting roster.

`Stage$.List$()` exposes pending registrations for inspection. Failed
dispatch drops the queue. This transaction covers scheduling requests.
It does not publish or roll back physical files. Lockfile discovery
recognizes the file-backed scheduling call and its existing disk-read
capability.

## Focused evidence

The CLI test rejects file-backed registration without read permission.
With permission, the scheduled callback runs at `Normalized`. The
manager tests check same-stage schedule stability, failure rollback,
priority order, forward-only registration and the explicit filters.
The lockfile tests check that the qualified scheduling call requests
disk reads and ordinary AST insertion does not. Logs are retained under
`target/plugin-scheduler/`.

The focused runs passed 115 plugin tests, 15 lockfile tests and three
CLI plugin pipeline tests. Debug and release builds completed. The
generated Node/WASM bridge passed with both compiler builds, and all
five quick LLVM determinism cases passed. Praetor found no new
diagnostics in the edited files.

The Cargo runner completed all 4,200 quick checks. Two Nextest runs
were interrupted before reaching a verdict. The separate active-source
conformance sweep also passed.

- 2026-11-30T23:52:11+01:00 — Completed scheduler ownership and file-read enforcement. Quick, conformance, plugin, lockfile, release and WASM gates passed. Phase validation and persistent artifact publication remain open.
