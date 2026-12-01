---
schema: "codex-work-plan/v1"
created_at: "2026-12-01"
status: "confirmed"
baseline_commit: "aa5ed14c0"
supersedes: []
superseded_by: []
related: [
  "docs/plans/2026-11-30-233021-plugin-scheduler-ownership.md",
  "docs/plans/2026-11-30-222409-qualify-metropolitan-wasm-generator.md",
  "docs/plans/2026-11-16-ffi-contract-and-metaprogramming.md",
]
---

# Stage validation and protocol disposition

## Purpose

Close the FFI contract plan's G2 gap (generated code is trusted) and the
wasm repair sequence's step 2/3, and dispose of the orphaned
`lib/ffi/gen_protocol.bv`. Concretely:

- **S1 — Stage guard**: refuse declaration synthesis at `Typed` and later;
  admit body-bearing `defn` generation at `Typed`+ (gated by
  `verify_bodies`); record the read-only-vs-re-check decision.
- **S2 — Artifact publication transaction**: stage `FileWrite$(…, true)`
  artifacts into the VFS; publish to disk only at build success.
- **S3 — Compile-time match expressions**: `Expr::Match` evaluation parity
  with the statement form.
- **S4 — `gen_protocol.bv` disposition**: delete the orphaned generator and
  its import from `metropolitan.bv`.
- **S5 — Strict imports + artifact assertions**: explicitly required plugin
  imports fail closed; per-generator artifact assertions.

Research evidence: `.opencode/plans/2026-12-01-resumption-research.md`.
Prerequisite: publish the two local commits (`3c0aeb0e5`, `aa5ed14c0`) to
`origin/main` (fetch first; temp-branch push per lane convention).

## Approach and alternatives

### S1 — stage guard (the G2 closure)

**Decision: read-only late phases + refusal, NOT a re-check path.**

`check_types` runs exactly once (`src/compile.rs:614`), after the `Resolved`
hook (line 511) and before the `Typed` hook (line 778). Anything synthesised
at `Typed`+ is never typechecked. The alternative — re-running
`check_types` after late hooks — loses because facts computed between hooks
(normalizer, marshalling rewrites at line 729, proofs at line 959+) are not
re-derived for late-inserted items; a second pass would check a different
program than the one the frontend analyses consume. The refusal rule closes
G2 mechanically: the macro layer already distinguishes generated items
(tainted indices + expansion traces, `src/macros/eval.rs:199-210`), so the
guard needs no new machinery beyond the `stage` value already threaded
through `eval_nav_call`.

Rules:
1. `proto`, `TypeDef` and `frgn` (ForeignBinding) items produced by
   `Quote$`/`Insert$`/`Set$` at any stage later than `Resolved` are a compile
   error naming the correct stage (`Parsed`/`Resolved`).
2. Body-bearing `defn`/`txn` may be generated at `Typed`+; at the `Verified`
   hook (line 1059), every tainted definition not yet proof-checked is
   registered with `verify_bodies` (`src/analysis/verify_bodies.rs:157`) so
   the existing gate covers it.
3. All other AST mutations at late stages are permitted as-is today
   (statement-level edits don't create declarations; the guard targets only
   the declaration surface).

Enforcement point: a single helper `check_declaration_stage(stage,
item_kind)` called from the `Insert$`/`Set$`/`Quote$` handlers where a
`TopLevel` declaration enters the program. The error message follows the
helpful-diagnostics house style (what/why/fix: "generated `proto` at
`Typed` cannot be typechecked; generate it at `Parsed` or `Resolved`").

### S2 — artifact publication transaction

`FileWrite$(path, content, true)` currently writes to disk immediately
(`src/macros/eval.rs:1361-1395`), outside the block rollback
(`evaluate_stage_block`, line 143). Change:

1. Persist-flagged writes are staged into `pm.vfs` under a reserved
   namespace (e.g. `__pending__/…`) instead of disk.
2. A new manager method `publish_artifacts()` flushes `__pending__/` to
   physical disk; called once at build success (after linking, in
   `src/compile.rs`), and skipped on any error path.
3. `FileRead$` reads consult the VFS first (already true — line 1410+), so
   plugins can read their own staged artifacts mid-build.
4. Determinism: a second write to the same path in the same stage wins
   (last-write-wins, matching VFS `HashMap` semantics); cross-build
   retries produce byte-identical output for the same source.

Tests to pin: failed build leaves no new physical files and preserves
earlier successful artifacts; retry after failure republishes identical
bytes; `virtual://` semantics unchanged; the existing
`tests/wasm_ffi_bridge.sh` still passes (its `test -s ffi-out/wasm/…`
assertions now depend on the success-path publication).

### S3 — match expressions

`eval_nav_chain` (`src/macros/eval.rs:480`) has no `Expr::Match` arm — it
falls to the catch-all error at line ~622. Add: evaluate the scrutinee,
first-match-wins over `arm.patterns` via `pattern_matches_nav` (the
statement-form helper used at line ~710), guard evaluation when present,
arm body evaluated as an expression value (its `term`/final value is the
result). No new pattern grammar — reuse the statement form's `Pattern`
handling verbatim.

### S4 — gen_protocol disposition

`lib/ffi/gen_protocol.bv` is orphaned: its only importer
(`lib/ffi/metropolitan.bv:18`) is imported by nothing; `proto_shim` /
`export_add.so` appear in no test or stdlib. Its header was lost to a stray
hunk in `5f2107bc5` (2026-08-10). Restoration would revive a hardcoded
dlopen path (`export_add.so`, lines 41-42) and a two-argument `sscanf` that
drops arguments beyond two (lines 74-77). **Disposition: delete the file and
remove `import "lib/ffi/gen_protocol"` from `metropolitan.bv`**, with a
provenance comment in `metropolitan.bv` recording the decision and the path
to revival (data-driven repair against the shared export ABI description,
per the FFI contract plan §5.2). If the owner prefers repair over deletion,
the plan records that as the alternative; deletion is the honest state —
a broken generator with no consumers is worse than a missing one.

### S5 — strict imports + artifact assertions

1. **Strict imports**: an import by name of a plugin module that fails to
   parse/load fails the build with an error naming the module; opportunistic
   imports (wildcard/directory scans) keep the lenient path.
2. **Artifact assertions**: `tests/wasm_ffi_bridge.sh` already asserts
   artifacts; add a shared gate in the FFI generator tests that each
   generator's output files exist, are non-empty, and (where linkable)
   link. Keep this light: one helper script, not one big test.

## Invariants

1. **I1 — late declaration synthesis is refused.** A `$(Typed)` block that
   `Insert$`s a `proto`/`TypeDef`/`frgn` fails the build with an error naming
   `Parsed`/`Resolved`. *Pinned by:* `test_stage_guard_refuses_late_proto`
   (compile-fail fixture) and `test_stage_guard_allows_resolved_proto`.
2. **I2 — early generated declarations reach normal checking.** A
   `$(Resolved)` block that `Quote$`+`Insert$`s a well-typed declaration is
   typechecked (bad types are rejected; good types compile). *Pinned by:*
   `test_resolved_generated_defn_typechecked` (positive + negative).
3. **I3 — late body-bearing defns pass verify_bodies.** A `$(Typed)` block
   generating a body-bearing `defn` is proof-checked by the existing gate;
   an unverifiable body fails. *Pinned by:*
   `test_late_generated_defn_verify_bodies`.
4. **I4 — failed builds publish no artifacts.** A failing stage leaves no
   new physical files; earlier successful artifacts survive. *Pinned by:*
   `test_failed_build_publishes_nothing` + `test_successful_build_publishes`
   (the wasm bridge test's assertions are the integration pin).
5. **I5 — publication is idempotent.** A retry after failure republishes
   byte-identical artifacts. *Pinned by:* `test_retry_republishes_identical`.
6. **I6 — match expressions match the statement form.** Same first-match
   order, guards, and value propagation. *Pinned by:*
   `test_match_expression_parity` (mirrors the statement-form test cases).
7. **I7 — orphaned generator removed.** `gen_protocol.bv` deleted;
   `metropolitan.bv` compiles without it; no test references it. *Pinned by:*
   `metropolitan.bv` compile gate + grep gate.
8. **I8 — strict import failure.** A required plugin import that fails to
   parse fails the build naming the module. *Pinned by:*
   `test_strict_import_fails_closed`.

## Named tests

- `test_stage_guard_refuses_late_proto` — compile-fail fixture: `$(Typed)`
  block inserting a `proto`; asserts error text names the correct stage.
- `test_stage_guard_allows_resolved_proto` — `$(Resolved)` block inserting
  the same declaration compiles.
- `test_resolved_generated_defn_typechecked` — generated `defn` with a type
  error is rejected by `check_types`; correct version compiles.
- `test_late_generated_defn_verify_bodies` — `$(Typed)` generated `defn`
  with an unverifiable body fails the gate; sound body passes.
- `test_failed_build_publishes_nothing` — stage block writes a staged
  artifact then fails; asserts no physical file, VFS rolled back.
- `test_successful_build_publishes` — build success flushes staged
  artifacts to disk; `tests/wasm_ffi_bridge.sh` green.
- `test_retry_republishes_identical` — failure, retry, byte-compare.
- `test_match_expression_parity` — scrutinee dispatch, `|` alternatives,
  guards, `term` propagation in expression position.
- `test_strict_import_fails_closed` — broken required import fails;
  opportunistic import recovers.
- `test_metropolitan_compiles` — `metropolitan.bv` after S4 (or the repaired
  `gen_protocol.bv` if the owner picks repair).

## Change history

- 2026-12-01 — Plan drafted from the resumption research note.
- 2026-12-01 — Owner confirmed the pipeline (PLAN CONFIRMED); status set to
  confirmed.
