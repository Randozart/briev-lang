# 2026-12-05 — Origin branch cleanup: delete all 21, no code merges

## Context

`git branch -r --list "origin/*"` (minus `main`/`HEAD`) showed 21 branches.
Deep assessment (see `2026-12-05-origin-branch-assessment.md`) found that
**zero of them contain unmerged, wanted work**:

- 11 are already upstream (patch-identical to commits on main via
  `git cherry origin/main <branch>`).
- 6 are superseded by a newer/better implementation on main
  (`server_loop` G22, verify cluster, `..default()` in webstack_opts,
  wasm32 baseline at 2 vs branch's 11, etc.).
- 3 are self-declared negative experiments (`nested-sret`, `nested-b3-hoist`,
  `nested-enum-b3`) — documented in
  `2026-12-05-nested-enum-experiments-rejected.md`.
- 1 is a rejected experiment (`ptr-provenance-fence-retirement`) — main kept
  the volatile fence active.

AGENTS.md branch hygiene (2026-12-03) says stale unmerged branches should be
deleted after verifying their commits are either already in main or explicitly
not needed; rejected experiments must be documented in `.opencode/plans/`
before deletion. That documentation now exists (this file + the two notes).

## Invariants

1. **No code is added to main.** The only commit on main is this documentation.
   - *Pinned by:* `git show --stat <docs-commit>` shows only `.opencode/plans/`
     files.
2. **All 21 non-main origin branches are gone.**
   - *Pinned by:* `git branch -r --list "origin/*" | grep -v "origin/main\|origin/HEAD"`
     returns zero lines after deletion.
3. **Fork remotes are untouched.** `fork/`, `otto/`, `otto2/` are contributor
   remotes and must not be deleted (AGENTS.md).
   - *Pinned by:* `git remote -v | grep fork` still lists `fork` and the
     `fork/*` branches remain.
4. **Local branches and worktrees are untouched.** Only `main` survives locally;
   the four worktrees (`briev-lang`, `briev-compiler-baseline`,
   `k3-baseline-trunk`, `p1-base`) remain.
   - *Pinned by:* `git branch -l` → `main`; `git worktree list` unchanged.
5. **Main's tip is unchanged** except for the docs commit.
   - *Pinned by:* `git log -1 --format=%H` on origin/main after push equals the
     docs commit; `git status` clean.

## Named checks (the "tests")

These are the verification steps GRIND runs, in order:

1. `git fetch origin` — confirm no concurrent push landed on main.
2. `git branch -r --list "origin/*"` — record the 21 branches (expect 21 +
   main + HEAD).
3. Delete in groups:
   - **Group A (already upstream, 11):**
     `feat/cli-help`, `fix/census-summary-quoting`, `fix/glue-fixture-values`,
     `feat/entry-convergence-fix`, `feat/stdlib-path-check`,
     `feat/tail-loop-lowering`, `feat/verify-string-handles`,
     `feat/verify-tuples`, `fix/list-struct-return`, `fix/wasm-tuple-abi`,
     `experiment/task-board-structured`
   - **Group B (superseded, 6):**
     `feat/net-server-lifecycle`, `feat/verify-contract-atoms`,
     `feat/verify-summaries`, `feat/verify-phase1-baseline`,
     `fix/webstack-opts-fields`, `fix/wasm32-read-narrowing`
   - **Group C (negative experiments, 3):**
     `experiment/nested-sret`, `experiment/nested-b3-hoist`,
     `experiment/nested-enum-b3`
   - **Group D (rejected experiment, 1):**
     `feat/ptr-provenance-fence-retirement`
   Each deletion: `git push origin --delete <group...>` and confirm the
   per-group `git branch -r` count decreases by the expected amount.
4. `git branch -r --list "origin/*"` — expect exactly `origin/main` + `origin/HEAD`.
5. `git remote -v` + `git branch -r --list "fork/*"` — fork untouched.
6. `git branch -l` → `main` only; `git worktree list` → the four known worktrees.
7. Commit the docs (`git add .opencode/plans/2026-12-05-origin-branch-*.md` +
   this file) with a message recording the assessment. Push to main.
8. `git fetch origin && git log --oneline -2 origin/main` — the docs commit is
   the tip; `git status` clean.

## Out of scope

- No code changes. No merges. No PRs to close (PR #219 remains for the owner
  to close manually — it is superseded by #222, which is merged).
- No local branch or worktree deletion (both were already cleaned in the prior
  session).

## Undo

`git push origin <tip> <branch-name>` can re-create a branch from a commit that
still exists in the reflog/objects. The branch tips are recorded in the
assessment note (e.g. `2805db650`, `9a922d045`, `2ed66530c`, …), so each
deletion is reversible while the objects remain reachable from those hashes.
