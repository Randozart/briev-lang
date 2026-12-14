# Test scratch isolation: no fixed paths under `target/` (2026-12-13, PLAN)

## Why

`tier1_corpus_reports_stdout_drift` failed inside `gate.sh quick` on 2026-12-13:
`ran == 1` against the expected 2, after 229 s, with the failure list containing
`thread panicked` rather than a fixture name. The same test passes alone in 9.25 s.
`tier1_corpus_reports_all_failures` flaked the same way on 2026-12-12.

That is not noise and not "the machine was busy". It is a shared-path race, and
nextest `-j 8` (added in `2c68cfed9`) plus the reality of two agents running
`gate.sh quick` on the same checkout (two manifests were live simultaneously
today, `20261213T151635Z…` and `20261213T153428Z…`) makes it reachable.

## Findings (file:line)

1. **The two synthetic sweeps use fixed directories.**
   `tests/daily_use_smoke.rs:533` → `target/briev_sweep_drift_test`,
   `:713` → `target/briev_sweep_collect_test`. Each test does
   `remove_dir_all` → `create_dir_all` → writes fixtures → sweeps → `remove_dir_all`.
   Two processes therefore delete each other's fixtures *while the other is
   sweeping*.

2. **Every build output path is fixed and process-shared.**
   `try_build_link_run_profile_in` (`:126-138`) writes to
   `target/briev_daily_use_smoke/<name>__<slot>` and does `remove_dir_all` on it
   first. Eleven sites in the same file read artifacts from that fixed tree
   (`:290`, `:320`, `:349`, `:917`, `:988`, `:1374`, `:1455`, …). Under two
   concurrent suites, the corpus sweep (`slot = "corpus"`, one directory *per
   fixture*) and the inspection tests race on the same paths — a build that starts
   while another process is recreating the directory sees "no such file".

3. **A vanished fixture is a panic, not a report.**
   `sweep_one_fixture` (`:585-586`) does
   `std::fs::read_to_string(...).unwrap()`. When another process removed the
   directory, the worker thread panics; `sweep_fixtures` records the unhelpful
   `"thread panicked"` (`:687`) and `ran` is short by one — precisely the observed
   `ran == 1`, with no indication of *which* fixture.

4. **The same class exists elsewhere, at lower severity**: `bv_stress.rs`
   (`target/bv_stress_tmp`, `…_findings`), `checkfree_emission.rs`,
   `cli_args_test.rs`, `countable_body_foreach.rs`, `fs_smoke.rs`, `dir_smoke.rs`,
   `ir_skeleton.rs`, `run_record.rs`, `saltpetre_gemm_baseline.rs`,
   `xxhash_parity.rs`. They do not flake today because their binaries are not run
   twice concurrently often — but the mechanism is identical.

5. **Why the directory must stay under the repo.** `target/` is inside the project
   root, and the compiler resolves `lib/std` from the fixture's project root; a
   `/tmp` fixture finds no project root (the comment at `:710-712` records this).
   So the fix is a unique *leaf*, never a new parent outside `target/`.

## Root cause, stated once

A scratch path is a **fact about one run**, but it is spelled as a constant shared
by every process on the machine. The harness kept two things in one name that must
be kept apart: the *role* of the directory (`drift`, `collect`, `<fixture>__<slot>`)
and the *identity* of the run. Golden Rule 26 in test clothing: give the fact a
lifetime by construction (a per-process root) instead of by discipline (everyone
remembering not to run the gate twice).

## Invariants

1. **Every scratch path under `target/` is unique to the process that created it.**
   Pinned by `scratch_paths_are_private_to_the_process` (new): two calls in one
   process share a root; the root contains the pid; the path is not a bare
   constant.
2. **Two sweeps over the same fixture list can run concurrently and both see every
   fixture.** Pinned by `two_concurrent_sweeps_both_see_every_fixture` (new): two
   threads, two distinct scratch dirs, both `ran == 2`. This test is the gate's
   teeth — with the current fixed directories it cannot be written at all, which is
   why it is introduced together with its disproof (see Stage 4).
3. **A fixture that cannot be read is reported by name.** Pinned by
   `missing_fixture_is_reported_by_name` (new): a listed fixture deleted before the
   sweep yields a failure containing the fixture name, never `"thread panicked"`.
   Positive floor: the companion fixture in the same list still reports `ran == 1`.
4. **Artifact inspection tests read the same root the build wrote to.** Already
   true today by constant; after the change, true by construction. Pinned by the
   eleven existing inspection assertions continuing to pass unchanged in intent
   (`float_bit_reinterpret__bitcast`, `owned_tail_transfer__ownedtail`,
   `divergent_loop_attrs`, `arena_folded_loop__arena`, `arena_free_cast__freecast`,
   `accel_lane_report__gate`, `float16_roundtrip__f16`, …).
5. **The set of fixed scratch paths does not grow.** Pinned by
   `no_new_fixed_scratch_paths` (new meta-gate in
   `tests/scratch_path_isolation.rs`): scan `tests/*.rs` for
   `target/<literal>` scratch paths and compare against a checked-in manifest of
   the known ones; fail on additions, and fail if the scan inspects fewer than a
   declared floor of files.
6. **Nothing outside `target/` is used for scratch.** No new temp roots, no
   `/tmp`, no `$HOME`. Pinned by the same meta-gate (any `temp_dir()`/`/tmp` in the
   scanned set is an addition).
7. **Cleanup never deletes another process's work.** `remove_dir_all` is only ever
   called on a path this process minted. Pinned by the concurrency test (invariant
   2), which fails immediately if cleanup is not private.

## Design

A single helper pair in `tests/daily_use_smoke.rs` (and mirrored where needed):

```rust
/// Root for this process's scratch tree under `target/`.
///
/// The pid makes it unique across concurrent gate runs; the timestamp guards
/// against pid reuse. `OnceLock` so every helper in this binary resolves the
/// same root (build and inspection must agree).
fn scratch_root() -> &'static Path { … }          // target/briev-test/<pid>-<nanos>
fn scratch_dir(role: &str) -> PathBuf { … }        // scratch_root().join(role)
```

- `try_build_link_run_profile_in`: `out_dir = scratch_dir(&format!("{name}__{slot}"))`.
- drift/collect tests: `let dir = scratch_dir("dirs/drift")` / `…"dirs/collect"`.
- the eleven inspection sites: `scratch_dir("<name>__<slot>")` — the same call the
  builder made, so the two cannot drift apart.
- `sweep_one_fixture`: `read_to_string` becomes a `FixtureResult` with
  `error: Some(format!("{name}: cannot read fixture: {e}"))`.
- `sweep_fixtures`: keep the fixture name alongside each `JoinHandle` so a panic is
  reported as `"{name}: worker panicked"` instead of `"thread panicked"`.
- Cleanup: each test removes its own `scratch_dir(role)`; the process root is left
  behind (it is under `target/`, gitignored, and removed by `cargo clean`). No
  cross-process cleanup, ever.

## Stages

- **S1** Add `scratch_root`/`scratch_dir`; route the builder and the two sweep
  tests. No behaviour change, paths only.
- **S2** Route the eleven inspection sites; run `daily_use_smoke` alone.
- **S3** Diagnostics: name the fixture on unreadable input and on a panicked
  worker.
- **S4** New tests: invariance 1, 2, 3 + the meta-gate (invariant 5/6) with its
  known-path manifest.
- **S5** Verification: `gate.sh quick` **twice concurrently** (the exact condition
  that produced the flake), both must pass; then the normal single run.
- **S6** Extend the manifest fix to the other files listed in finding 4 —
  opportunistically, in their own commit, since each needs its own concurrency
  argument.

## Disproofs to run and record (Golden Rule 27)

- **Invariant 2 against the old code**: write the concurrency test first, run it
  with the fixed directories still in place, and record the failure (`ran == 1` or
  a fixture-read panic). Then apply S1 and record it passing. If the test passes on
  the old code, the test is not testing the race and must be rewritten.
- **Invariant 3**: delete a fixture between listing and sweep; before S3 the
  recorded failure is `"thread panicked"`, after S3 it names the fixture.
- **Invariant 5**: add a temporary `target/briev_new_thing` literal to a test file
  and confirm the meta-gate fails naming the file and line; remove it and confirm
  green. A gate that cannot fail on a planted violation is not a gate.
- **Floor**: the meta-gate asserts it scanned at least the number of test files
  present at this commit (recorded in the manifest header), so an empty glob cannot
  pass.

## Cost and risk

- S1–S4 touch one test file plus one new test file; signatures unchanged.
- The one real risk is a test that depended on the literal path string (a hardcoded
  `target/briev_daily_use_smoke/...` read). All eleven such sites are enumerated in
  finding 2 and converted in S2 — the list is the checklist.
- No compiler, gate, or product code changes. Nothing here can change emitted IR,
  benchmark numbers, or the run register.

## Verification plan

| stage | command | expected |
|---|---|---|
| S2 | `cargo test -p briev-compiler --test daily_use_smoke` | all pass, same count as today |
| S3 | new `missing_fixture_is_reported_by_name` | names the fixture; companion still runs |
| S4 | `cargo test -p briev-compiler --test scratch_path_isolation` | green, floor met |
| S5 | two overlapping `bash scripts/gate.sh quick --timeout-seconds 3200` | both `pass`, no `ran == 1` |
| S5 | `bash scripts/gate.sh quick` once, alone | 4476/4476 (recorded in `benchmarks/RUNS.md`) |

## Implementation notes (what changed versus this plan)

**The first design was wrong and the new test caught it.** Keying build outputs by
`<name>__<slot>` under a per-process root is not enough: nextest runs tests in
threads *within one process*, and the corpus sweep itself spawns a thread per
fixture, so two sweeps in one process collide on the same role.
`two_concurrent_sweeps_both_see_every_fixture` failed on the first attempt with

```
sweep 1 must see both fixtures, failures: ["zz_two: worker panicked"]
```

— which also demonstrated the S3 diagnostic working (the panic is named). The fix
is a **scope**: `scope_of(fixture_dir)` reduces the fixture directory to a path
segment (`tests/tier1` → `tests-tier1`), and the output path becomes
`scratch_dir("{scope}/{name}__{slot}")`. Distinct corpora are now distinct
directories by construction, in one process or across many.

The eleven artifact-inspection sites name the same scope (`tests-tier1/...`), which
is exactly the coupling the plan identified — the suite caught the one site
(`arena_scope_reset_gate`) that had been written as a closure and did not go
through the literal rewrite.

## Observed failures (Golden Rule 27)

- **Concurrency test, unscoped roles**: `sweep 1 must see both fixtures, failures:
  ["zz_two: worker panicked"]` — the gate has teeth, and it fired on real code.
- **Meta-gate, planted literal**: adding
  `Path::new("x").join("target/briev_planted_probe")` to the gate file produced
  `new fixed scratch path(s) under target/: ["target/briev_planted_probe"]`.
- **Missing-fixture test**: before S3 the same shape produced `"thread panicked"`;
  after S3 it names `00_vanished` and the surviving fixture still reports `ran == 1`.

## State

- `tests/daily_use_smoke.rs`: 58/58 pass (333 s), all fixed paths gone
  (`grep 'target/briev_' tests/daily_use_smoke.rs` → nothing).
- `tests/scratch_path_isolation.rs`: green; manifest holds 38 known prefixes and
  the floor is 170 scanned files (179 exist).
- Registered in `QUICK_INTEGRATIONS`.

## Outcome (2026-12-13)

Commits: `ca6f88092` (daily_use_smoke + meta-gate), `d0f2fc15f` (cli_args_test),
`f51e34b3f` (bv_stress), `b7140ae4b` (fs/dir/run_record/xxhash + `common::scratch_root`),
`b934832f4` (the `CARGO_TARGET_TMPDIR` sweep), `223796865` (BUGS), `eae22d689`
(ir_skeleton + device-register).

Manifest: **38 → 15 prefixes**. Converted: daily_use_smoke (13 sites), cli_args_test,
bv_stress, endprogram_status, fs_smoke, dir_smoke, run_record, xxhash_parity,
projections, float_licence, float_division_ieee, the eleven `CARGO_TARGET_TMPDIR`
users, ir_skeleton, device-register.

### What the concurrent pair actually proved, and what it cannot

Running two full `gate.sh quick` in one checkout reproduces the original flake on
demand — it named, in seven rounds, every suite still holding a shared path:
`cli_args_test`, `bv_stress`, `endprogram_status`, `fs_smoke`, `dir_smoke`,
`run_record`, `xxhash_parity`, `projections`, `diagnostics`, `ir_skeleton`. That is
the experiment working as designed.

It also found the **limit of the experiment**: after all paths were converted, a
concurrent pair still failed once (`ir_skeleton`, before its conversion, then no
reproducible casualty afterwards but both runs sharing `target/`). Two gates in one
checkout contend on cargo's own build directory — object files, test binaries, the
`target/release/brievc` that `ir_skeleton` invokes. **No test-scratch fix can
remove that**, and it is not the flake that started this work: concurrent
*verification* belongs in separate worktrees (`git worktree add`, as used for the
benchmark suite), not two gates over one `target/`.

So the criterion this plan set — "two overlapping gates both pass" — was the wrong
criterion. The right ones, both met:

1. **Per-suite duplicate runs** (the same test binary twice, concurrently) pass for
   every converted suite. Cheap, targeted, and it isolates the scratch class from
   cargo's build directory.
2. **A single gate alone passes**: `20261213T193042Z-a7c0ddcff0df` at `eae22d689`.

### Two pre-existing failures surfaced (BUGS.md, not fixed here)

- `interpreter_callable_txn` (not in QUICK_INTEGRATIONS, so nothing ran it per
  commit): 2 of 22 fail with
  `HeapError("StringData# requires a heap-backed String …")` — semantic, unrelated
  to paths.
- `thread_pin` times out on both copies — the known operator-timeout behaviour from
  the 2026-12-10 baseline entry.

## Postscript: the pins had absorbed a foreign edit (and the manifest is empty)

Two findings from finishing the job:

**The debt list is empty.** All 38 fixed scratch prefixes are converted; what
remains is `DELIBERATE_SHARED` with a reason each — the saltpetre gemm claim, three
persisted failure/findings directories, and the toolchain's `target/compiler-in-briv`.
The gate splits deliberate from debt, fails on any debt, and asserts it still SEES
the deliberate ones so an empty report cannot pass.

**A depth lesson.** Putting the per-process root two segments under `target/` broke
three suites that build fixtures there and depend on relative resolution
(`learn_briev_examples`, `rbv_list_each_wasm`, `release_package`). The leaf is now
ONE segment under `target/` (`target/briev-test-<pid>-<nanos>/`), the same depth as
the `target/briev_*` constants it replaces.

**Pin regeneration is a measurement.** `ir_skeleton` went red for 21 fixtures
because I regenerated the pins in a tree that also carried another session's
uncommitted compiler edit. Rebuilt in a dedicated worktree at the same commit, the
pins matched and the sweep is green. Same rule as the benchmark suite: a number
taken over someone else's working tree is not a number about this commit.

Two compiler defects surfaced by running suites that QUICK does not include, both
recorded in BUGS.md and both independent of this work (identical on two concurrent
copies): `ch06_string` emits `@str.46` undefined, and `list_int_each_wasm` uses
`%t3` as i32 having defined it i64.
