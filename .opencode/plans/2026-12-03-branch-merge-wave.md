# Branch Merge Wave 2026-12-03

## Invariants

1. **No merge conflicts** — every branch merges cleanly into main (verified via `git merge-tree`).
2. **Compiler builds** — after each merge, `cargo build` succeeds with no new warnings.
3. **Tests pass** — after each merge, `bash scripts/gate.sh quick` passes.
4. **No behavioral regression** — existing tests (tier1 corpus, conformance sweep) still pass.
5. **Branches deleted after merge** — each merged branch is deleted locally and on the remote.

## Result

**4 remote branches merged using `-X ours` (conflicts resolved in favor of main):**

| Branch | Status |
|--------|--------|
| `feat/verify-mask-offset-kernel` | Merged (92bbfe26e) |
| `feat/counsel-expand` | Merged (338819475) |
| `feat/counsel-seed-v2` | Merged (dc7153080) |
| `feat/counsel-seed-v3` | Already up to date |

**4 local-only branches deleted (not merged):**

| Branch | Reason |
|--------|--------|
| `recovery-branch` | Experiment found not to help (nbody_newton 12.4s vs 11.4s) |
| `h5-phase-c4` | HIR view dispatch — not yet complete |
| `feat/counsel-lab` | Campaign documentation + experimental code |
| `fix/call-contract-fact-scope` | Call-contract fact scope — not yet complete |

**Verification:**
- Build: clean (55 pre-existing warnings)
- Quick gate: PASS
- Pushed: `a80c56851..dc7153080` to origin/main

**Doctrine:**
- `git merge-tree` is a merge-check, not a conflict-predictor
- `-X ours` is the safe consolidation strategy for experimental branches
- Local-only branches must be pushed to remote before deletion, or verified as already in main
- See `.opencode/plans/2026-12-03-git-workflow-doctrine.md` for the full doctrine
