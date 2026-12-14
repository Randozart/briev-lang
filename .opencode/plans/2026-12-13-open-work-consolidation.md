# Open-work consolidation: PRs, issues, and the bugs the sweep found (2026-12-13, PLAN)

Everything outstanding in one place, ordered by dependency, with the evidence each
item rests on and the gate that closes it. Written after the division-semantics and
test-scratch arcs landed (`main` = `c790c2d16`, gate pass 4476/4476).

## State of play

| surface | state |
|---|---|
| `main` | `c790c2d16`, gate `pass` (4476/4476), 46/46 benchmarks build, `nbody_newton` 0.64x of C |
| open PRs | **#234** (reclamation, already merged as `ac610394a` — PR not closed), **#236** (reclamation perf refactor), **#238** (`brievc test` native linking) |
| open issues | #239, #237, #232, #231, #226, #4, #2 (7) |
| known compiler defects (BUGS.md, no issue) | `nbody_newton_soa` (post-loop dominance), `ch06_string` (`@str.46` undefined), `list_int_each_wasm` (`%t3` i64/i32), `interpreter_callable_txn` (`StringData#` on host bytes), `nbody_newton_accel` (unbounded) |
| the umbrella | **131 of 180 test binaries are never selected by the per-commit gate** |

## The umbrella problem, stated once

`scripts/gate_selection.py` names 49 integration suites; `tests/` holds 180. Every
"pre-existing failure nobody noticed" of the last two days came from the other 131:
`interpreter_callable_txn`, `ch06_string`, `list_int_each_wasm`, and the six
scratch-path suites that only failed under concurrency.

A suite nobody runs is not a test. Worse, it decays: `interpreter_callable_txn` has
been failing unnoticed long enough that nobody remembers whether it ever passed.

**The fix is not "add 131 suites to QUICK"** — the gate is already 16 minutes with
`-j 8`. It is a *tier* structure with a census that refuses silence:

- **T0 (per commit, quick)**: what QUICK has today, plus any suite owning a
  compiler construct changed in the diff (already partially there via
  `gate_selection.py`'s path→suite map).
- **T1 (nightly / pre-push)**: the other 131, run in one `gate.sh full`.
- **T2 (release)**: cross-target, toolchain matrix, benchmarks.

Census gate (the thing that makes T1 real): `tests/gate_census.rs` reads
`gate_selection.py` and `tests/*.rs`, and fails when a suite is in **neither** T0
nor a checked-in T1 manifest — with the list of unassigned suites. A suite must be
*assigned* somewhere; silence is a failure. Positive floor: must see ≥ 180 suites.

## Work items, dependency-ordered

### Phase 1 — clear the PR queue (do first: everything else touches what they touch)

| item | disposition | why the order |
|---|---|---|
| **#234** | **close as merged** (`ac610394a` is in `main`; verify by `git merge-base --is-ancestor`), delete the branch if remote-only | it is already upstream; an open PR for merged code is a false signal |
| **#238** | **land first of the two live PRs.** It rebases over today's scratch change trivially (`tests/common/mod.rs` only gains; the branch touches `brievc test` linking). Its own note reports `bv_stress_promotion_loop_passes_on_known_finding` failing "while looking up its manifest entry" — that is the scratch-path class, **already fixed**, so expect it green after rebase | smallest, closes #237, and its failure report is stale |
| **#236** | **land last.** It rewrites `src/analysis/reclamation.rs` (+`owner_jobs`, `storage::store_at`, epoch memory facts, `Rc`→`Arc`). Every reclamation bug below lives in that file, and any fix written before it lands is a rebase | biggest, and it is the foundation for #231/#232-class fixes |

For each: rebase onto `main`, run `gate.sh quick` **on a clean worktree of the
rebased branch** (not in the shared tree), and land with `git push origin
HEAD:main` after `git fetch`.

### Phase 2 — the census gate (unblocks "we don't know what's broken")

- **2a** `tests/gate_census.rs` + `tests/gate_manifest.toml` (suite → tier). Fails on
  unassigned suites; floor on suites seen.
- **2b** `scripts/gate_tiers.sh --tier 1` running T1 in parallel shards, with the
  `RUNS.md` row.
- **2c** One T1 run, and **file an issue per red suite with its first failing
  assertion** — that is how the 131 stop being invisible. Disproof: add a fake suite
  to `tests/` without assigning it, watch the census fail naming it.

### Phase 3 — compiler defects, cheapest-first, each with its repro

| # | defect | hypothesis to test first | gate |
|---|---|---|---|
| 3a | `list_int_each_wasm`: `%t3` defined i64, used i32 | `--split` + wasm target: the `.rbv` router emits the collection loop before the width channel records the element register. Probe: dump both records for `%t3` at emission | emitted-module check green; the existing test is the gate (currently red, so it *is* the disproof) |
| 3b | `ch06_string`: `@str.46` referenced, never defined | four producers mint `@str.N` (`emit_expr.rs:4515`, `emit_toplevel.rs:4400`, `mod.rs:5791/5809`). One mints a definition into a different module under `--split`, or the index counters disagree. Probe: print (mint site, index, module) per global and diff against references | the fixture builds; a census over emitted modules asserting every `@str.*` reference has a definition |
| 3c | `interpreter_callable_txn`: `StringData#` on host bytes | Rule 5 question first: what does *native* code do with the same program? If native materialises, the interpreter must; if native rejects too, the test is asserting an unimplemented feature and moves to `#[ignore]` with an issue | interpreter/binary parity fixture |
| 3d | `nbody_newton_soa`: post-loop block reads a body register | the swan-song collector routes post-hoist *identifiers*; this post-hoist references a computed expression. Needs provenance ("which region defined this operand") in the post-hoist | `llvm-as` accepts the module; `tests/benchmark_compile.rs` covers it |

3d is the largest and belongs **after** #236 lands, since it is the same analysis
family.

### Phase 4 — open issues

| issue | nature | plan |
|---|---|---|
| **#239** qualified enum-variant constructor `Result.Ok(v)` panics in an impl block | parser/elaborator panic — a panic is always a bug | minimal repro → `typechecker`/`parser` fix; **panic-freedom gate**: a fuzz-lite corpus of expression forms must never panic (extends `cargo_fuzz_support`) |
| **#237** `brievc test` drops `#Link` libraries | **closed by #238** (Phase 1) | #238's own regression |
| **#232** discarded JSON tree per field update | merged as #234 | verify with the PR's measurements, close #232 |
| **#231** nested `Result` construction replaces the payload with the variant tag | codegen; likely the same tuple/variant materialisation family as the BASE/MONO layout bug (BUGS.md 2026-12-09) | repro → fix or fold into that bug's workstream |
| **#226** self-tail recursion with a mutating object parameter is not loop-lowered | cleanup after the self-call defeats TCO | needs the loop-lowering pass to see the cleanup; a *correctness* bug (stack overflow), not just perf |
| **#4** compile on Mac | platform support | out of scope for this plan; needs a macOS runner decision from the owner |
| **#2** `#export` → C-callable static library | feature | already largely present (`export defn`, glue); needs a spec decision, not code-first |


## Phase 1 executed: what landed, what stopped, and why

**#234** — was already in `main` as a SQUASH, not a merge (`ac610394a` has one
parent; its content created `src/analysis/reclamation/overwrite_loop.rs`). PR
closed with the commit named. Verified with `git merge-base --is-ancestor`.

**#238** — landed as `9dc015f79` after a rebase with one conflict (`BUGS.md`, both
sides adding entries: kept both). Gate `pass` (4476/4476, `20261213T225050Z`).
PR and issue #237 closed.

Landing it exposed a defect on `main` that the worktree made visible:
`bv_stress_promotion_loop_passes_on_known_finding` required a line in
`tests/bv_stress_findings.txt`, which `.gitignore:24` (`tests/*`) excludes — so it
passed only on machines where a stress run had already written the ledger, and
failed on any fresh checkout or CI. Fixed in `813d1db53`: both controls now create
the manifest they judge. Disproof: run them with the ledger moved aside.

**#236 — NOT landed, and this is a decision, not a difficulty.** Its rebase has
exactly one conflict, in `src/backend/mod.rs`, and that conflict is semantic:

- #236's build-time win comes from making the AST reclamation plan lazy: it becomes
  `Option<ReclamationPlan>`, computed only when `debug_assertions`, `BRIEV_DRIFT_DIR`
  or `BRIEV_DIAG_RECLAMATION` ask for the drift oracle.
- #234 (now in main) changed that call to
  `analyze_with_loops(items, …) -> (ReclamationPlan, overwrite_loop::Plan)` and
  **consumes the AST-side result for emission** (`src/backend/llvm/overwrite_loop.rs`,
  `emit_stmt`): the loop plan is not an oracle, it is codegen input.

So the two PRs want opposite things about the same analysis. Resolving by hand would
mean either (a) computing it eagerly anyway — silently deleting #236's headline win
while keeping its diff — or (b) splitting `analyze_with_loops` into a
loops-only pass (always, for emission) and a reclamation-plan pass (lazy, oracle),
which is a design change in the file the PR itself rewrites.

**(b) is the right answer, and it needs its own plan entry**: it is implementable —
`analyze_with_loops` builds the graph once and derives both — but the split must be
measured (#236's claim is build time) and it must not perturb the loop plan that
`overwrite_loop.rs` consumes. Until then #236 stays open with this note, rather than
landing as a quiet regression of its own purpose.

## Invariants

1. **Every test suite is assigned to a tier.** Pinned by `gate_census::all_suites_are_assigned` (fails listing unassigned suites; floor 180).
2. **A red suite is never silently unrun.** Pinned by `gate_census::tier1_manifest_names_every_suite` and by one issue per red suite from the first T1 run.
3. **No PR merges from the shared worktree.** Pinned by the landing ritual in Phase 1 (clean worktree + gate on that worktree), recorded in the plan and the commit message.
4. **A panic is a bug, never a diagnostic.** Pinned by `#239`'s regression plus the expression-form corpus never panicking.
5. **Each compiler defect lands with the repro that fails before and passes after.** Pinned by the named test per row of Phase 3.
6. **Interpreter and native agree, or the difference is documented.** Pinned by the `StringData#` parity fixture (3c).
7. **No fix is written into a file another live PR rewrites.** Pinned by Phase 1 ordering: `reclamation.rs` fixes wait for #236.

## Named tests to add

| test | proves |
|---|---|
| `gate_census::all_suites_are_assigned` | invariant 1 |
| `gate_census::manifest_matches_the_tree` (bi-directional) | invariant 1, and that the manifest cannot rot |
| `rbv_list_each_wasm::per_instantiation_list_each_builds_for_wasm` (exists, red) | 3a |
| `learn_briev_examples::…ch06_string…` (exists, red) + `str_global_census` | 3b |
| `interpreter_callable_txn::string_data_on_host_bytes` | 3c |
| `benchmark_compile` (exists) + `ir_verify::no_orphan_str_globals` | 3b, 3d |
| `enum_variant_qualified_in_impl_does_not_panic` | #239 |
| `self_tail_recursion_with_mutating_object_param_is_loop_lowered` | #226 |
| `nested_result_payload_survives_construction` | #231 |

## Sequencing

1. **Week 1**: Phase 1 (three PRs: close #234, land #238, land #236), because #236
   rewrites the file that Phase 3d/3c touch. Then Phase 2a/2b.
2. **Week 2**: Phase 2c (first T1 run → issues filed), Phase 3a/3b (both small, both
   already have red tests as their disproof).
3. **Week 3**: Phase 4 quick wins (#239, #232 close-out, #237 via #238), then 3c.
4. **Week 4+**: 3d and #226/#231 after #236's analysis is in place.

## Risks and how each is caught

- **#236 changes reclamation semantics broadly.** Land it alone, with its own gate
  run and a re-run of the benchmark suite (reclamation affects allocation traffic).
  If it regresses a benchmark, that is a measurement, not an opinion: baseline table
  before, after, same machine.
- **The census gate will arrive red** (131 unassigned suites). That is its purpose —
  but to avoid "a gate that arrives red teaches people to ignore gates", it lands
  **with the manifest populated** (all 180 assigned), so it is green on arrival and
  fails only on *new* silence.
- **Two sessions editing `tests/`**: the scratch work showed how easily paths and
  pins collide. Phase 1's clean-worktree ritual exists for that reason; Cargo's
  `target/` is shared and two concurrent gates contend on it (measured today), so
  concurrent verification needs separate worktrees.
- **Issue #4 (macOS)** needs a hardware decision, not a code plan; excluded until
  the owner says otherwise.

## Phase 2 executed: the census, and what the tier found

**Landed.** `tests/gate_census.rs` (6bf3df712) + `scripts/gate_tiers.py`, with the
census registered in `QUICK_INTEGRATIONS` — a census nothing runs is the failure
mode it exists to prevent. Numbers at landing: **181 suites, 29 in T0, 152 in T1**.

The census fails on four things, each with a disproof run:
1. a suite in neither tier (silence);
2. a T0 name with no test binary — planting `"not_a_real_suite"` in
   `QUICK_INTEGRATIONS` fails it with `names suite(s) with no test binary`;
3. the census and the runner disagreeing about T1;
4. T1 shrinking below a recorded floor (152).

**First T1 run: 152 suites, 14 red**, filed as issue #242 with the first failing
test per suite and a note for the six already in BUGS.md. That number is the answer
to "how healthy is the test estate", and it could not be asked before today.

**Deviation from this plan, stated:** the plan said "one issue per red suite". I
filed **one tracking issue** instead. Fourteen issues would duplicate the six
existing BUGS entries and leave eight orphans nobody owns; a checklist with
evidence makes each visible, which was the requirement. #242 is the running record
for the tier.

**Runner defects the first run exposed** (fixed in 5c9726504):
- no per-suite time bound — `thread_pin` blocks by design and the run sat at
  139/152 for twenty minutes. `GATE_TIER1_TIMEOUT` (default 900 s) per suite now,
  with timeouts reported as their own class;
- the summary referenced `timed_out` before initialising it, so a *completed*
  152-suite run died at the finish line with `NameError`;
- killing the runner does not kill the test process tree: orphaned `thread_pin`
  binaries from a killed run survived six hours and made the next run hang. Clear
  them by name — `pkill -f thread_pin` matches the invoking shell (it killed this
  session's shell twice today).

**Next T1 work**, in the order the issue lists: the four never-recorded failures
(`hir_emit_plumbing`, `interpreter_data_cast`, `reactor_proof_cli`,
`cross_target_baseline`), then the three known codegen ones already in BUGS.md
(`@str.46`, `list_int_each_wasm`, `StringData#`), then the environment-dependent
rows that need a recorded baseline rather than a fix.

**Successor.** This plan is a record of what landed. The outstanding work it left
behind — including the T1 rows above, the `analyze_with_loops` split that unblocks
#236, the orphan defects in BUGS.md, and the decision-blocked issues — is
registered with evidence, first steps and closing gates in
`2026-12-14-followups.md`. Add new rows there, not here.
