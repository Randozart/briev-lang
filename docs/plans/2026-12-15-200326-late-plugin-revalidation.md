---
schema: "codex-work-plan/v1"
created_at: "2026-12-15T20:03:26+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "156b188e9"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-15-115943-hir-authority-and-native-stability.md", "docs/plans/2026-12-15-131227-hir-operand-port-and-frontend-inventory.md"]
---

# late-plugin-revalidation

## Purpose

Close the late-mutable-plugin soundness gap: a plugin edit at
Normalized, Verified, Allocated or Provenanced must not leave type, contract,
effect, allocation, thread or provenance facts stale for code generation.

## Approach and alternatives

Record whether each late AST stage edited the program. When an edit occurs,
re-run the same typed validation and invalidate/recompute the derived facts
whose inputs the edit can change before any consumer reads them. Keep the
existing stage order and existing no-edit behavior; do not silently convert
late stages to read-only, because the plugin contract exposes the live AST
through Provenanced.

A role-based read-only restriction was rejected: it would break the documented
live-AST model without proving that all useful late annotations are metadata
only. A fresh full compile from source on every edit was rejected as more
complicated and likely to change plugin visibility and diagnostic ordering.

## Scope and documentation

`src/plugin/mod.rs` (or a library helper), `src/pipeline.rs`, `src/compile.rs`,
`tests/plugin_pipeline.rs`, `docs/architecture/features/plugins.md`,
`docs/architecture/ir-layers-and-naming.md`, and the parent HIR plan. The
initial inventory must map which facts each late stage can invalidate and which
consumer reads them.

## Verification and evidence

- Reproduce the current late Normalized edit that introduces an undefined
  identifier (build currently succeeds and treats it as zero). After the fix,
  build rejects it at the late-stage boundary.
- Add a positive early edit control and a negative late edit for each affected
  fact class (type/reference, contract/effect, allocation/thread, provenance).
- Run focused plugin/HIR tests, quick gate, complementary conformance, locked
  build, Praetor and determinism checks. If allocation or thread facts are
  recomputed on edits, compare emitted IR for unchanged programs.
- Record the exact stage/fact invalidation matrix and evidence path.

## Change history

- 2026-12-15T20:03:26+01:00 — Plan created after read-only probe confirmed a
  Normalized plugin can insert an undefined reference and build still succeeds.

- 2026-12-15T20:49:30+01:00 — A late replacement of a constant reproduced
  an invalidated guard whose branch Typed had already erased. Keep guards in
  the live tree while late callbacks can edit it. Consume guard proofs from
  the final revision. Preserve the ordinary build path and rederive the
  normalized type universe rather than trusting its pre-edit entries.

- 2026-12-15T20:55:00+01:00 — Revalidation rebuilds the normalized type
  universe and preserves the strict report policy for accelerator capture.
  Native callbacks are conservatively considered edits because they can
  mutate either input. Guard elimination waits until all late callbacks
  finish. Software hold assignment programs require edits at Typed or
  earlier while the generated writes still depend on AST projection.

| Callback | Facts refreshed when edited |
| --- | --- |
| Normalized | Type universe, types, typed rewrites, target normalization, Silicon restrictions, termination, strict profile, ownership and task ABI, and reactive laws |
| Verified | Normalized checks plus protocol, foreign-call guards, watchdogs and enabled body verification |
| Allocated | Verified checks plus slice narrowing, escape/free checks, allocation, arena and thread plan |
| Provenanced | Allocated checks plus dangling-pointer validation |

Final commands are the focused plugin/hold/artifact tests, quick gate,
complementary conformance sweep, locked build, Praetor for source and tests,
LLVM determinism and AST/HIR IR parity. Evidence is collected outside the
repository under `/tmp/briev-late-plugin.0BtpPK`.

- 2026-12-15T21:06:29+01:00 — At the tested source hashes, quick passed 4,507 tests, the complementary conformance sweep passed, and 39 focused plugin, hold and artifact tests passed. Locked build and all-target checking completed with existing warnings. LLVM determinism was 5/5, AST/HIR parity 4/4, and four unchanged programs plus a read-only callback control had byte-identical emitted IR before and after. Praetor reported 2,126 source findings and zero test findings, including the existing compile_program size and complexity warnings. The local VITRIOL Lapis Occultus review called out guard lowering; the before/after constant replacement probe confirmed the earlier branch loss and its correction. Logs, the quick manifest and verified file hashes are in the evidence directory above.
