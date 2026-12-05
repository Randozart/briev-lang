# 2026-12-05 — Origin branch assessment: which can be merged?

Owner question: *"look into the origin remote branches and whether they can be merged —
carefully assess each for correctness and whether they should be merged."*

Method: `git cherry origin/main <branch>` (patch-id equivalence against upstream),
then for every `+` commit an explicit content check on main (`grep` for the symbols,
tests and functions the commit adds, plus a live test run), and for the enum
experiments a read of the author's own commit message.

## Verdict

**Zero of the 21 branches need merging.** Every branch is one of:

| # | Category | Branches | Action |
|---|----------|----------|--------|
| 1 | Already upstream (patch-identical) | 11 | delete |
| 2 | Superseded by a newer/better implementation on main | 6 | delete |
| 3 | Negative experiment, self-declared not mergeable | 3 | document + delete |
| 4 | Rejected experiment (owner kept the protected behaviour) | 1 | delete |

Four further branches (`feat/counsel-expand`, `feat/counsel-seed-v2`,
`feat/counsel-seed-v3`, `feat/verify-mask-offset-kernel`) were already fully
contained in main and were deleted during the previous cleanup.

## Category 1 — already upstream (11)

`git cherry` reports `-` for every commit: an equivalent patch is already on main.

| Branch | Commit | Evidence on main |
|---|---|---|
| `feat/cli-help` | e932ceb8c | main's `src/main.rs:22-45` has a **stronger** version: it honours `--` (`brievc run app.bv -- --help` passes the flag to the program) and writes usage to **stdout** for an explicit help request, keeping stderr for misuse. The branch lacks both. |
| `fix/census-summary-quoting` | f6b183a4c | landed as `f63688f43` ("escape the census summary's nested quotes", #109); `.github/workflows/verify-bodies-census.yml:84-86` shows the escaped `{s[\"errors\"]}`. |
| `fix/glue-fixture-values` | cb24091ca | `tests/glue_bridge_tests.rs:24,57` carry `values: HashMap::new()` with the S3/G1 comment. |
| `feat/entry-convergence-fix` | 5e7832ea8 | both added tests (`beginprogram_entry_skips_convergence_warning`, `reactive_body_that_never_advances_still_warns`) present on main. |
| `feat/stdlib-path-check` | 5a16ab947 | `CheckFlags` / `parse_check_flags` present; `src/pipeline.rs:205,998` carry `stdlib_path`. |
| `feat/tail-loop-lowering` | fcf505c85, 2fcbd1fa6 | `loop_lowerable_signature`, `tail_calls_match_arity`, `loop_storable_type`, `direct_tail_recursion_is_loop_lowerable` all present. |
| `feat/verify-string-handles` | fafbe0d13 | handle-length tests present. |
| `feat/verify-tuples` | 544cc308a | multi-value field-by-field proof present. |
| `fix/list-struct-return` | 47468d259 | `tests/fixtures/load/list_struct_return.bv` + `tests/list_struct_return.rs` present. |
| `fix/wasm-tuple-abi` | fc6192356 | BUGS.md correction present. |
| `experiment/task-board-structured` | 67d140f77 | app-side WIP whose content landed; no compiler surface. |

## Category 2 — superseded by a newer implementation (6)

`git cherry` says `+` because the patch text differs, but main carries an
equivalent-or-better implementation. Verified by symbol/grep, not by assumption.

| Branch | What it did | Why it is superseded |
|---|---|---|
| `feat/net-server-lifecycle` | added `lib/std/net/server_loop.bv` + smoke test | The module **already exists on main** (landed as PR #128, `e855c1271`) and is *richer*: main has `serve_listen_at(port, addr)` with a host-order IPv4 parameter (G22, 2026-11-21) plus `import "std/net/evented.bv"`; the branch only has the older `serve_listen(port)`. |
| `feat/verify-contract-atoms` | declared postconditions as call facts (proven 1015→2012) | All four added tests (`caller_proves_from_declared_bound`, `value_relational_contract_is_not_substituted`, `two_calls_to_one_callee_do_not_collapse`, `self_recursive_contract_contributes_nothing`) present on main. |
| `feat/verify-summaries` | model `Load#` as a width-bounded word | All five added tests (`byte_load_proves_the_byte_range`, `two_byte_load_proves_the_wider_range`, `wider_load_does_not_prove_a_narrower_bound`, `distinct_loads_do_not_collapse`, `word_width_load_stays_unmodelled`) present on main. |
| `feat/verify-phase1-baseline` | census buffering + SPEC §15.6 cast semantics | `scripts/verify-bodies-census.sh:42,131` buffer per-file entries (no post-hoc `sed`); `spec/SPEC.md:3799` has "§15.6 Casts: reinterpretation versus conversion". |
| `fix/webstack-opts-fields` | list the two new `BuildOptions` fields by hand | main's `webstack_opts` (`src/compile.rs:4397-4404`) uses `..BuildOptions::default()`, which **cannot** rot again when fields are added — strictly better than the branch's manual enumeration. |
| `fix/wasm32-read-narrowing` | wasm32 invalid IR 25→17→11 | Main's `config/cross-target-baseline.toml:52,62` records **aarch64 = 0, wasm32 = 2** (both #202 fixtures, documented debt). The branch target of 11 is far behind. Its *technique* — the producer records the width it emitted, the consumer reads the record — is exactly what later landed as Golden Rule 26's width channel. |

Evidence that the verify cluster is live, not just named: `cargo test --lib
verify_bodies` → **63 passed, 0 failed** on current main.

## Category 3 — negative experiments (3)

The author's own commit messages close these, verbatim:

- `experiment/nested-b3-hoist` (2805db650): *"BOUND<=2 matches, but from BOUND=3
  onward FSM state diverges because the nested next-state handle points into the
  hoisted sret slot that the next tcp_step overwrites. **Preserved as a negative
  result; not mergeable.**"*
- `experiment/nested-enum-b3` (9a922d045): *"BOUND=5 correct and FSM 0 malloc16,
  but BOUND=1M+ fsm_run_loop stack-overflows because sret allocas disable
  tail-call optimization. **Preserve as negative experiment; do not merge.**"*
- `experiment/nested-sret` (2ed66530c): *"FSM/ws fail at BOUND=50M (segfault)
  despite BOUND=5 output, so this is **preserved as a negative experiment, not
  the production slice**."*

These are documentation-by-branch. AGENTS.md requires the knowledge be recorded in
`.opencode/plans/` before deletion — see the companion note
`2026-12-05-nested-enum-experiments-rejected.md`.

## Category 4 — rejected experiment (1)

`feat/ptr-provenance-fence-retirement` (c626c2dcf) commented out
`self.fun.volatile_raw_ptr_params` in `emit_definition` with the note *"Re-enable
here if CI ptr_crossdefn fails."* Main has the fence **active** again
(`src/backend/llvm/emit_toplevel.rs:5233`), consumed at
`emit_expr.rs:4026` and `emit_stmt.rs:3738`. That is a deliberate decision
already taken in favour of the fence; the branch is a stale probe, not pending work.

## Why "clean merge" was the wrong signal

`git merge-tree` reported three branches as conflict-free
(`feat/cli-help`, `fix/census-summary-quoting`, `fix/glue-fixture-values`), and
the naive reading is "merge these three". They are in fact all already upstream —
and for two of them main's version is materially better (stdout + `--` handling;
`..default()`). Clean-merge-ability measures *textual* divergence only; with a
fast-moving trunk it says nothing about whether the work is still wanted.

The reliable discriminator was `git cherry` (patch-id) plus a content check of
every `+` commit on main. That found the answer was "merge nothing" rather than
"merge three, then six, then three".

## Recommendation

Delete all 21 branches after landing two documentation notes:
`2026-12-05-nested-enum-experiments-rejected.md` (the three negative enum
experiments) and this assessment. No code merge is warranted for any branch.
