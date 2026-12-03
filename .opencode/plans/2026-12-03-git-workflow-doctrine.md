# Git Workflow Doctrine — Branch Consolidation

## Findings

From the 2026-12-03 branch merge wave:

1. **`git merge-tree` is a merge-check, not a conflict-predictor.** It compares file content at the merge base; it does not predict actual merge conflicts when the branch has commits that touch the same lines main has since changed. It reported "0 conflicts" for all 7 branches, but every actual `git merge` failed.

2. **Manual conflict resolution is error-prone.** Taking `--ours` per file left conflict markers in `Cargo.toml` and `verify_bodies.rs`, producing unclosed-delimiter compile errors. Recovery required `git reset --hard origin/main`.

3. **`-X ours` is the safe consolidation strategy.** `git merge -X ours <branch>` automatically resolves every conflict in favor of main. For experimental branches where main is the authoritative version, this is exactly right: the branch's unique contributions (new files, new functions) land, while conflicting lines take main's version.

4. **Local-only branches are fragile.** If a branch exists only locally (no remote), deleting it with `-D` makes its commits unreachable except via reflog. Before deleting a local-only branch, either push it to the remote first (so it can be recovered), or verify its code is already in main.

## Proposed Doctrine

Add a new section to AGENTS.md Working Rules (after the existing "Branch hygiene" bullet):

### Git workflow: branch consolidation (2026-12-03)

**Conflict prediction:**
- `git merge-tree <main> <branch>` is a *merge-check* (is the branch already merged?), not a *conflict-predictor*. It reports "0 conflicts" when the branch's files are unchanged relative to the merge base, but actual merges can still conflict if main has moved forward.
- For actual conflict prediction, use a dry-run merge: `git merge --no-commit --no-ff <branch>` then `git merge --abort`. Or use `-X ours` / `-X theirs` which resolve conflicts automatically.

**Consolidation strategy:**
- For experimental branches where main is the authoritative version, use `git merge -X ours <branch>`. This resolves every conflict in favor of main: new files from the branch land (no conflict), modified files take main's version on conflict.
- For feature branches where the branch is the authoritative version, use `git merge -X theirs <branch>` or resolve conflicts manually.
- Always run `cargo build` + `bash scripts/gate.sh quick` after a merge to verify the compiler isn't broken.

**Local-only branch safety:**
- Before deleting a local-only branch (no remote), either:
  1. Push it to the remote first (`git push origin <branch>`) so it can be recovered, or
  2. Verify its code is already in main (via content check, not just `merge-tree`).
- Use `git branch -D <branch>` only after verifying the branch is either fully merged or explicitly rejected. Document rejected experiments in `.opencode/plans/` before deleting.

**Verification after merge:**
- `cargo build` — no new warnings
- `bash scripts/gate.sh quick` — tests pass
- `git push origin HEAD:main` — land the merge
- `git branch -d <branch>` — delete the local branch
- `git push origin --delete <branch>` — delete the remote branch (if it exists)

## Plan

1. Add the "Git workflow: branch consolidation" section to AGENTS.md Working Rules (after the existing "Branch hygiene" bullet).
2. Update `.opencode/plans/2026-12-03-branch-merge-wave.md` to reference the new doctrine.
3. Commit and push.

## Invariants

1. **`git merge-tree` is documented as a merge-check, not a conflict-predictor.**
2. **`-X ours` is documented as the safe consolidation strategy for experimental branches.**
3. **Local-only branches must be pushed to remote before deletion, or verified as already in main.**
4. **Verification gates (build + quick gate) must pass after every merge.**
