# Open PRs & follow-up research — 2026-11-29

## Git state (verified)

- Everything committed and pushed. `origin/main` = local `main`; `git status`
  clean except three untracked scratch files in `.opencode/plans/` (superseded
  by `docs/plans/2026-11-28-wasm32-width-channel-completion.md`).
- Latest push: `f199584a0` (epoch-first record reads) + `29996c226` (CI guard
  fixes) landed on main.

## Open PRs (2)

### PR 174 — `fix(llvm): native width regressions from the wasm32 width-channel wave`

**Status: all 19 checks SUCCESS + 1 SKIPPED. MERGEABLE. No review yet.**
(`gh pr view 174` — statusCheckRollup group-by: `{SKIPPED:1, SUCCESS:19}`)

What it does (2 commits on `2679bded4`, based on my `29996c226`):

1. **`404d47af3` — `begin_function` clears the width channel.** Fixes the
   same-name record shadowing I fixed in `f199584a0` with epoch-first reads,
   but by a different mechanism: instead of teaching readers to prefer
   `get_current`, it clears the channel at the function boundary so no
   fact survives a `define` at all. Mid-body `restart_register_names`
   still preserves facts (epoch bump only), matching the
   `rbv_list_each_wasm` preservation requirement.
2. **`2679bded4` — cast-lane callee parameter resolved at the target width.**
   Fixes the **Browser gates** failure (`Lint_to_str_bitcast_invalid` trap in
   `collection_snapshot.grow_items`): the `Int → String` lane resolved the
   callee's `Int` parameter at a hardcoded `64` while `int_to_str` is emitted
   at the target width (`i32` on wasm32) — a call-signature mismatch.
   Byte-identical on x86-64. Adds
   `test_cast_int_to_string_lane_matches_callee_width_on_wasm32`.

**Critically: the PR's CI fixes BOTH pre-existing failures I had verified and
handed forward as task 34:**

- `Workspace tests` → SUCCESS (was failing on `obj_globals` + `bit_string_roundtrip`)
- `Browser gates` → SUCCESS (was failing on `Lint_to_str_bitcast_invalid`)

and its BUGS.md entry claims `rbv_list_each_wasm` passes too.

**Interaction with my session's work (`f199584a0`):**

- The PR **reverts two pieces of my epoch-first wave**:
  - the obj_globals harvest + `get_current`-first read in the call marshaler
    (its `begin_function` clear makes the harvest unnecessary there);
  - my String-return record stamp at the call boundary
    (`record_value_width(v, "ptr")`) — same reason.
- It **keeps** my `compare_width_for` harvest + epoch-first read
  (`emit_expr.rs:11313` in the PR), which fixes the daily_use_smoke
  foreach-dominance failure via a different consumer path.
- It **keeps** my `box_handle_for_slot` String/Blob membership and
  `emit_state_store_i64` ptr-record ptrtoint arm (helper fixes for router),
  converting the boxed-word literals to a named `context::BOXED_WORD` const
  (rule-17 DRY) with a `width_literal_ratchet` budget drop
  (emit_expr 439→435, emit_toplevel 279→276).
- Textually MERGEABLE into main, but the diff shows it **reverts my
  `f199584a0` marshaler changes** (the hunk deletes my obj_globals comment
  block and `.get_current`), so merging after main means the PR's mechanism
  replaces mine for the marshaler, keeping mine for the comparator. The two
  mechanisms are complementary, not contradictory — but the *combination*
  (clear-at-boundary AND epoch-first reads) needs one green full-gate run to
  be confident. PR CI already runs exactly that combination (it contains both
  my pushed commits via its base and its own clear-on-boundary), all green.

**Semantics check I did:** the PR updates the old
`begin_function_documents_why_it_does_not_clear_the_channel` pin — the pin
now asserts `begin_epoch` + `get_current` survive, and adds an assertion that
`get("%t7")` is `None` after a body boundary ("the any-epoch reader is
gone"). Note: `get()` itself is NOT removed; the clear makes any-epoch reads
of *previous bodies* impossible, which is the same guarantee.

### PR 173 — `fix(hir): treat 'dest <- value' as a store in the release pass`

**Status: mergeable; the previously failing `Workspace tests` /
`Browser gates` / `Default gates` on the PR were the SAME main-trunk
failures my hotfix wave fixed (its head predates `29996c226`).**
- Root cause documented in the PR body: `owned_storage.rs`'s `rewrite_list`
  had no `HirStmtKind::ArrowAssign` arm, so `dest <- value` never ran
  `uses()` on the inserted value — an owned local published into the returned
  container stayed in `owned` and was `coll_destroy`ed at defn exit while the
  caller still held it → SIGSEGV with no diagnostic.
- Fix: add the `ArrowAssign` arm to `rewrite_list` + `use_stmt` (target =
  read, value = escape), mirroring the Assign-into-non-local arm.
- Tests: 3 new owned_storage units (red before), `tests/list_struct_return.rs`
  + fixture (SIGSEGV before, golden after at O0/O3, AST+HIR).
- BUGS.md 2026-11-22 `List<struct>` return entry → FIXED; decision D40 in the
  value-destination-ownership decision record.
- Needs a **rebase onto current main** (or a CI re-run after merge) because
  its "Workspace tests FAILURE" evidence is stale — those failures were mine
  and are fixed on main.

## Recommended order

1. **Merge PR 174 first.** Its CI is fully green *including* the combination
   with my pushed main. It supersedes two of my marshaler-local mechanisms
   with a stronger container-level invariant (clear at boundary), and fixes
   the two pre-existing failures (obj_globals/browser-trap) plus
   rbv_list_each_wasm — closing task 34's item (a) and most likely (b).
2. **Re-run `daily_use_smoke` + `rbv_router` + `rbv_list_each_wasm` on main
   after the merge** — the PR's CI green covers them, but the merge-commit
   combination deserves one direct run (cheap: `scripts/gate.sh quick`).
3. **Rebase PR 173 onto the post-174 main** and re-run CI; its own fix is
   orthogonal (owned_storage release pass, not width), and its fixture
   (SIGSEGV) is a distinct real bug.
4. **My task 34 disposition then becomes**: verify both follow-up items are
   closed by 174 (Browser gates + rbv_list_each_wasm are green in its CI —
   confirm on main post-merge), and delete them from the follow-up list.
5. Optional cleanup: the three untracked `.opencode/plans/*` scratch files
   (superseded content) — delete or move under docs.

## What I verified vs what I'm relying on the PR's CI for

Verified myself (read the diff, ran nothing on the PR branch):
- file list and diff hunks (667-line diff, 10 files);
- the PR keeps my compare_width_for harvest and epoch-first comparator read;
- the PR reverts my marshaler get_current-first + String-return record stamp
  (replaced by the boundary clear);
- the PR updates the old test pin and adds the wasm32 lane-width test;
- its CI rollup: 19 SUCCESS / 1 SKIPPED / 0 FAILURE, including Workspace
  tests and Browser gates.

Relied on PR CI (not independently executed): the runtime evidence
(obj_globals golden output, router.rbv build, collection_snapshot browser
snapshot, rbv_list_each_wasm pass).
