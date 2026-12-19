---
schema: "codex-work-plan/v1"
created_at: "2026-12-19T10:15:00+01:00"
timezone: "Europe/Amsterdam"
status: "in_progress"
baseline_commit: "18f4c06bf"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-18-233752-issue309-310-conversions.md", "docs/plans/2026-12-18-233331-issue-303-305-rbv-regressions.md"]
---

# local reconciliation with origin/main

## Purpose

Reconcile the main checkout with `origin/main` without losing the local-only
commits or the concurrent session's uncommitted work. Preserve formatting
changes and integrate only work that is not already superseded by merged
upstream decisions.

## Baseline and current state

- Local `main`: `18f4c06bf` (7 commits ahead of the merge base `a74451840`).
- Remote `origin/main`: `8418bf206` (13 commits ahead of the merge base).
- Uncommitted work at reconciliation start: 27 modified tracked files and 9
  untracked files, covering overlapping drafts of #303-#305, #309/#310, a #308
  nocapture experiment, and unrelated formatting.
- The uncommitted work was snapshotted before any branch operation on
  `wip/local-reconciliation-20261219` as commit `39595e00f`.

## Scope and approach

1. Keep the local-only `when` condition-table commits intact on `main`.
2. Merge `origin/main` into local `main`, resolving overlaps using the merged
   upstream decisions:
   - #309 keeps the accepted implicit numeric element conversion and lowers it
     through the value-semantic `sitofp` lane.
   - #310 keeps the merged type-directed `Load#` implementation and tests.
   - #303-#305 keeps the merged RBV projection, marshalling, visibility and
     balanced `b-each` template implementation.
3. Compare `wip/local-reconciliation-20261219` with the reconciled tree. Bring
   forward only unique fixes that do not contradict settled decisions. Known
   unique work to verify and integrate: the match-arm guard `Bool` typecheck
   (local tests already exist in `3fe39a7c8`, but the committed code computed
   `guard_ty` without checking it).
4. Leave superseded or refuted experiments on the WIP branch for audit and
   record their disposition here. This includes the alternative #309 rejection
   policy, the #308 `nocapture` experiment (refuted by the #308 investigation),
   duplicate #303-#305/#310 implementations/tests, and stale plans.
5. Keep formatting changes: run `cargo fmt` on the reconciled tree rather than
   reverting formatting-only diffs.
6. Run focused regression tests, the quick gate, the complementary conformance
   sweep, the full gate for shared compiler changes, Praetor validation on
   changed source directories, and `git diff --check`.
7. Commit in coherent steps, push `main`, and verify local `main` is clean and
   matches `origin/main`.

## Alternatives and tradeoffs

- Committing the WIP directly onto `main` and then merging would make the
  overlap resolution repeat the same conflicts and would accidentally carry
  rejected #309/#308 semantics. A temporary WIP branch preserves the work
  while allowing the merged decisions to remain authoritative.
- Reverting the concurrent session's formatting instead of keeping it would
  violate the user's standing instruction to keep formatting changes.

## Affected contracts and docs

No new language contract is introduced by reconciliation. The merged #309/#310
and #303-#305 contracts from `origin/main` remain authoritative. This plan is
the record of WIP disposition; any unique accepted fix will carry its own dated
provenance comment in source.

## Verification

- `cargo build` without new warnings.
- Focused tests for the brought-forward guard fix and affected merged areas.
- `bash scripts/gate.sh quick`.
- `cargo nextest run -p briev-compiler --lib -E 'test(~conformance_sweep)' --no-tests fail` (or the repository fallback).
- `bash scripts/gate.sh full` because shared compiler/LLVM files are merged.
- `praetor validate --warn --target <changed source directories>`.
- `git diff --check`, clean `git status`, and local `main` equal to
  `origin/main`.

## Change history

- 2026-12-19T10:15:00+01:00 — Created before merging `origin/main`; WIP snapshot
  already isolated on `wip/local-reconciliation-20261219` (`39595e00f`).
