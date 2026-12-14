# Follow-ups after the open-work consolidation (2026-12-14, PLAN)

The register of everything outstanding as of `main` = `fac855563` (gate `pass`,
`20261214T071603Z`), with the evidence each row rests on, the first step, and the
gate that closes it. This document is the successor to
`2026-12-13-open-work-consolidation.md`: that plan records what landed and why;
this one records what is left and in what order.

**Register discipline.** A row may be added, split, or marked done — never
silently dropped. "Done" means the gate named in the row passes *and* the
disproof of that gate has been run (Golden Rule 27). A row that turns out to be
wrong gets a correction line, not deletion: the wrong belief is part of the
record.

## Why the order is what it is

1. **Trust infrastructure first (FP-1, FP-2, FP-3).** Everything below is
   verified by a gate. A gate that is red for a missing artefact (#243) or one
   that never runs (T1 before today) makes every later claim provisional.
2. **Then the unrecorded failures (FP-2 group 1).** Four suites have been failing
   with nobody knowing since when. Until they are triaged, "green" is a statement
   about a subset.
3. **Then codegen families (FP-2 groups 2–3, FP-6).** These share analysis:
   `@str.N` minting, the width channel, reclamation.
4. **Design-blocked and decision-blocked last (FP-4, FP-7).** They need work or
   authority that no amount of ordering supplies.

Sizes are honest: **S** ≤ half a day, **M** ≤ two days, **L** needs a plan of its
own. They are estimates, and estimating wrong is not an error — hiding the size
is.

---

## FP-1 · `gate.sh quick` is red on a fresh checkout (#243) — S

**Evidence.** Reproduced twice on 2026-12-14 in clean worktrees at `fac855563`:
`ir_skeleton_sweep` reports `21 failing fixture(s): … cannot run brievc freshness:
No such file or directory`. `tests/ir_skeleton.rs` executes
`target/release/brievc`, and `gate.sh quick` builds only the test profile.

**Why it matters.** A fresh clone, a new worktree, or any CI job that runs only
the gate is red for a reason with no relation to the commit. This is the same
class as the `bv_stress` ledger precondition (`813d1db53`): the gate's verdict
depended on ambient state.

**First step.** Inventory every suite precondition of this kind — grep the tests
for `target/release` and `target/debug`, then decide per artefact: build it, or
make the suite skip with a loud reason (never silently pass).
`tests/ir_skeleton.rs` already has the right diagnostic for the *stale* case
(`:173`, "target/release/brievc is STALE — rebuild it"); the failure here is the
*missing* case (`:160`, `Path::join` then spawn), which surfaces as a raw
`No such file or directory` from 21 fixtures at once. Same message, one branch.

**Options.**
- (a) `gate.sh` builds `--release --bin brievc` once (~6 min cold, cached after).
  Honest reading of "the gate runs the checks"; costs one cold build per fresh
  tree, including CI.
- (b) `ir_skeleton` falls back to the debug binary with a warning and refuses
  only when it cannot establish freshness. Faster, weaker: the pins would then be
  produced by an unoptimised compiler on fresh trees and by the optimised one
  everywhere else — a pins-drift hazard.

Recommend (a) for `brievc`, and (b) only where the artefact is genuinely optional.

**Done when.** A clean `git worktree add` at `main`, with no `target/`, runs
`bash scripts/gate.sh quick` to `pass`. **Disproof:** run exactly that before the
fix and record the red output in the commit message.

---

## FP-2 · The T1 baseline: 14 of 152 suites red (#242) — S–L by group

**Evidence.** `python3 scripts/gate_tiers.py --tier 1 --run` at `6bf3df712`:
152 suites run, 14 red, one row per suite in #242 with its first failing test.

The 14 are not one problem. Four groups, ordered by what each teaches:

### Group 1 — never recorded anywhere (do first)

| suite | failing test | first hypothesis |
|---|---|---|
| `hir_emit_plumbing` | `analysis_carries_hir` | the typed-HIR path dropped an analysis field; check `AnalysisResults` against the AST path for the same program |
| `interpreter_data_cast` | `data_casts_and_json_roundtrip_terminate_and_preserve_values` | a `Data`-category cast terminates differently in interpreter vs codegen (the 2026-11-19 `Ptr<Int>`-as-`Data` family) |
| `reactor_proof_cli` | `external_events_leave_reachability_open` | external events keep a reachability obligation open — is that the intended proof model or an unmodelled sink? |
| `cross_target_baseline` | `a_failure_with_both_markers_is_debt_not_refusal` | a classifier test: either the debt ratchet moved or the classifier counts "refused" and "debt" in the wrong order (the exact bug class of `d2ec569e9`) |

Each is **S** to triage, **S–M** to fix. Output of the triage is a BUGS.md entry
with the mechanism, not a comment in the test.

### Group 2 — known codegen defects, three bugs behind three suites

| defect | suites | state |
|---|---|---|
| `@str.N` referenced but never defined | `learn_briev_examples` (`ch06_string`) | BUGS.md 2026-12-13: four producers mint `@str.N` (`emit_expr.rs:4515`, `emit_toplevel.rs:4400`, `mod.rs:5791/5809`) — instrument (mint site, index, module) per global and diff against references. **M** |
| `%t3` defined i64, used i32 | `rbv_list_each_wasm` | BUGS.md 2026-12-13: the width channel *caught* it; probe which record says i64. `.rbv` list-each on wasm, so possibly the router path. **M** |
| `StringData#` refuses host bytes | `interpreter_callable_txn` | BUGS.md 2026-12-13: Rule 5 question first — what does *native* code do with the same program? If native materialises, the interpreter must; if native rejects too, the fixture asserts an unimplemented feature and moves to `#[ignore]` with this row linked. **S** once answered |

### Group 3 — environment and precondition rows (cheapest, most deceptive)

| suite | what it actually is |
|---|---|
| `thread_pin` | **hangs by design** — its cases wait on a signal. A test that hangs is not a passing test; give it an internal deadline and a diagnostic (`S`). Orphans from killed runs survive the runner and hang the *next* run — see the runner note below |
| `saltpetre_gemm_baseline` | fails in 5 ms: claim/lock precondition, not the GEMM. The claim path is deliberately shared across processes (`DELIBERATE_SHARED` in `tests/scratch_path_isolation.rs`); a stale claim file from a killed run is the prime suspect. `S` |
| `rbv_router` | wasm host import `free` requires a callable — a host-import contract question. `M` |
| `wasm32_parity` | wasm traps at `txn_entry` (exit 120) while native exits 0 — real divergence, needs a reduced program. `M` |
| `tier2_payload_abi` | `Count#` needs `op Count` on `Result<List<Int>, Int>` — a missing protocol arm, or the fixture is over-specified. `S` to decide, then `M` |
| `abv_runner_parity` | PTX suite: `ptx_affine_reads_and_signed_shifts_require_static_bounds`. GPU lane; needs the device correctness gate, not just `llvm-as`. `M` |
| `width_literal_ratchet` | `no_file_exceeds_its_width_literal_budget` — red means a backend file now contains more hardcoded target widths than its budget in `config/width-literals.toml` (budgets *record* existing debt; only the over-budget direction fails). Decide per file: remove the literal, or raise the budget **in the same commit** with the reason. Never edit the budget alone. `S` |

**Runner notes (learned 2026-12-14, fixed in `5c9726504`, worth not relearning):**
a per-suite timeout is necessary (`thread_pin` cost 20 minutes of a run); killing
the runner does not kill the test process tree — orphan `thread_pin` binaries
survived six hours and hung the next run; and `pkill -f thread_pin` matches the
invoking shell (it killed the session's shell twice).

**Done when.** `python3 scripts/gate_tiers.py --tier 1 --run` reports `0 red`;
every row above is either fixed or carries a recorded baseline entry with a
reason. **Disproof:** the current red list in #242 *is* the disproof — the gate is
known to fail, so a green result means the rows closed, not that the check is
blind.

---

## FP-3 · Nothing runs T1 on a schedule — M (and the arc's biggest loose end)

**Evidence.** The census (`tests/gate_census.rs`) proves every suite is
*selected* by some tier. It does not prove T1 ever *ran*. Today T1 runs only when
a human types `scripts/gate_tiers.py --tier 1 --run`. The 14 red suites are the
proof that "someone will run it" is false: they were red for months.

Without this row, T1 decays back into the gap it was built to close, one ignored
nightly at a time.

**Options.**
- (a) **Nightly GitHub Actions job** running T1, appending a `RUNS.md` row via
  `scripts/run_record.py`, with the run's red list as the job summary. The
  recording half already exists (`scripts/gate_tiers.py:111-113` writes the
  `gate:tier1` row), so the missing piece is only the workflow. CI cost: the
  observed wall time of ~45 min on 4 cores; shard with nextest `-j`.
- (b) A pre-push hook (blocked: AGENTS.md forbids re-enabling the pre-commit hook;
  pre-push is untested policy — needs an owner decision).
- (c) A weekly job plus a local `gate.sh tier1` subcommand, acknowledged as
  weaker.

Recommend (a) with a **positive floor**: the job fails if it ran fewer than 152
suites, so an empty selection cannot report success (the exact `gate.sh`-analysing-
nothing defect named in AGENTS.md).

**Done when.** A scheduled workflow exists, has produced at least one green or
explicitly-triaged run, and its floor assertion has been disproved once (force the
suite list empty, watch it fail).

---

## FP-4 · #236 needs the `analyze_with_loops` split — L (design)

**Evidence.** PR #236 is OPEN, CI-green, rebasing with exactly one conflict in
`src/backend/mod.rs`, and that conflict is semantic, not textual:
`analyze_with_loops(items, live, universe) -> (ReclamationPlan, overwrite_loop::Plan)`
(`src/analysis/reclamation.rs:1079`) is called once from
`src/backend/mod.rs:677`, and `overwrite_loop::Plan` is **codegen input**
(`src/backend/llvm/mod.rs:4300` copies it into `ctx.overwrite_loops`;
`overwrite_loop.rs:16/25` reads it during emission). #236's win comes from making
that analysis lazy in release builds, which is only sound if nothing downstream of
emission needs the plan — and #234 made the loop plan exactly that.

**Why it cannot be hand-merged.** Either the plan is computed eagerly (deleting
#236's headline win while keeping its diff) or lazily (silently dropping
`overwrite_loop` emission). Both are the "rewrote it and lost the point" failure.

**The split to write** (two functions, one shared core):
1. `analyze_loops_only(items, universe) -> overwrite_loop::Plan` — always, for
   emission. This is the cheap half: it inspects transaction bodies for
   overwrite-loop shapes and shares no state with the ownership solver.
2. `analyze_ownership(items, live, universe) -> ReclamationPlan` — lazily, when a
   consumer exists: `debug_assertions`, `BRIEV_DRIFT_DIR`,
   `BRIEV_DIAG_RECLAMATION`, and #236's own "retain the AST proof whenever an
   overwrite-loop candidate exists" condition.
3. `analyze_with_loops` remains as the composition, so no call site changes except
   the eager one at `mod.rs:677`, which becomes `analyze_loops_only` +
   conditional ownership.

**Acceptance (not the build-time number).** The PR's own measurement is on
Codebender with its compiler pin — useful as a *prior*, not reproducible here.
What this repo can prove: (i) byte-identical emitted `.ll` for the whole corpus at
the same commit with ownership-analysis on vs off (the `ll_determinism_check.sh`
machinery already does two-process byte comparison); (ii) `gate.sh quick` + the
benchmark smoke; (iii) `overwrite_loop` emission still fires on the fixtures that
exercise it — assert a non-zero count of `ctx.overwrite_loops` hits, so a silently
empty plan cannot pass.

**Done when.** #236 lands as the split, with the corpus IR-identity evidence in
the commit message, and #241/"reclamation plan" consumers unchanged in output.
**Disproof:** force the ownership analysis to be skipped in a release build and
watch the overwrite-loop fixtures still emit (they must); force it to be skipped
while an overwrite-loop candidate exists and watch the assertion fire.

---

## FP-5 · BUGS.md hygiene: stale OPENs and orphan defects — S

**Stale, proven:** the 2026-12-13 entry "native integer `/ 0` exits 0 with junk
output (OPEN)" is no longer true — `emit_int_div_guard`
(`src/backend/llvm/emit_expr.rs:12788`, four call sites) landed in `8838e8bfe`
with `tests/float_division_ieee.rs` arms. A stale OPEN makes a fixed bug look
broken, and it hides the fact that the gate exists. Rewrite the entry as FIXED
with the commit and the test named; do not delete it (historical record).

**Orphan defects** — open in BUGS.md, no issue, therefore invisible on the issue
board. Each needs an issue (or a row here saying why not):

| defect | BUGS.md | disposition |
|---|---|---|
| `nbody_newton_soa` post-loop dominance | 2026-12-13 | issue: needs post-hoist provenance; gate `llvm-as` accepts the module |
| `nbody_newton_accel` runs unbounded | 2026-12-12 | issue: a benchmark must have a real time budget |
| 7 of 68 benchmarks no longer compile | 2026-12-12 | issue: a compile-regression census with a floor |
| `hir/owned_storage.rs` matches type NAMES (Rule 19) | 2026-12-10 | issue: Rule 19 workstream, currently IN PROGRESS |
| `arg_float("--x")` drops the sign of `-0` | 2026-12-13 | issue (minor): parse sign and magnitude separately |
| `tier1_corpus_reports_*` parallel flakes | 2026-12-12/13 | one issue for the family: the fix direction is a build/run lock on the scratch dir, both members named |

**Rule to adopt:** a BUGS.md entry that is still OPEN after a week gets an issue
number in its heading. An entry nobody can see on the board is a diary, not a
tracker.

---

## FP-6 · Open correctness issues

### #239 — qualified enum constructor panics in an impl block — M

`Result.Ok(v)` inside `impl` panics at `emit_expr.rs:5834` ("method call '.Ok()':
no member 'Ok' on ''") while bare `Ok(v)` works and the qualified spelling works in
a node body. **A panic is always a bug** independent of the wrong-code aspect.

**First step.** Reduce to the minimal `impl`-block program, then find where the
qualified path becomes a member call with an empty receiver — parser (`.` chain
binding) or elaborator (`impl` self-type context). **Gate:** the repro compiles
and runs; plus a panic-freedom sweep over expression forms in the existing
`cargo_fuzz_support` harness, with a positive floor on cases executed.

### #231 — nested `Result` in a match arm replaces the payload with the variant tag — M

Prints `1` instead of `37`: the call to `read_number` receives the enclosing
result's destination, and constructing the outer enum writes its tag over the
integer before `unwrap` reads it. Same family as the 2026-12-09 BASE/MONO layout
bug. **Gate:** the issue's program prints `37`, plus a destination-management
assertion that a constructed enum's tag store does not alias a live payload read.

### #226 — self-tail recursion with a mutating object parameter is not loop-lowered — L

Stack overflow; correctness, not only performance. The cleanup emitted after the
self-call defeats TCO. **First step.** Confirm the emitted shape (a `call` plus
post-call cleanup that references the parameter object). Then the loop-lowering
pass must see the cleanup: either move the cleanup before the recursive call when
it cannot observe the call's effects, or lower to a loop that carries the mutated
object. **Gate:** the repro returns instead of overflowing, and a census asserts
the transformation applied (positive floor: it must attempt ≥1 loop per tail-recursive
defn it recognises).

### #232 — discarded JSON tree per field update — S to verify, then close

BUGS.md 2026-12-11 says this was the allocating-globals reclamation defect,
addressed by #234's content (in `main` since `ac610394a`). **First step.** Run the
issue's repro against `main`; if clean, close with the commit named; if not, it
becomes a real row here. Do not close on the strength of the merge alone.

### #240 — PTX backend lacks `Count#` — M (GPU lane)

Intrinsic-registry audit item (Hardware-manipulation L1). Needs the PTX tier's
intrinsic coverage table updated *and* the census that proves coverage, not a lone
match arm (Rule 15/23).

### #241 — GGUF KV string arrays overflow the stack with large element counts — M

Likely a fixed-size stack buffer in the GGUF reader (`lib/` or stdlib), not the
compiler. **First step.** Reduce to a `.bv`/stdlib-level repro and confirm the
allocation site; if it is a stdlib buffer, the fix is a heap allocation with a
documented bound.

---

## FP-7 · Decision-blocked (owner, not code)

| item | decision needed | why it cannot be coded first |
|---|---|---|
| **#4** compile on Mac | Does the project own a macOS runner? Which target triple is supported (`aarch64-apple-darwin` only, or x86 too)? | The per-architecture checklist (`docs/architecture/per-arch-checklist.md`) requires a gate per row; without hardware, a "Mac support" commit is untestable and would be a claim, not a feature |
| **#2** `#export` → C-callable static library | Is the exported surface the GLUE ABI (`glue-ffi.md`) or a new spec'd C ABI? Does `#export` mean *this* ABI or a marker for the existing `export defn`? | `export defn` + glue already exist; adding a second spelling without a spec decision creates two ways to say one thing (Rule 21's delimiter-load principle applied to keywords) |

---

## Deliberate non-items

- **Stale local branches.** Branch hygiene (`AGENTS.md`, 2026-12-03) applies, but a
  cleanup sweep is its own small task with its own record; it blocks nothing here.
- **Foreign uncommitted work in the shared tree** (`src/backend/llvm/coll_scaffold.rs`,
  `benchmarks/RUNS.md`, a plan file from another session). Not mine to commit or
  revert; the register simply does not claim them.
- **`nbody_newton_accel`'s timeout and the corpus flakes** are folded into FP-5
  rows rather than given suites of their own, because their mechanism is named and
  the fix is shared.
- **#236's Codebender build-time numbers** are a prior, deliberately not an
  acceptance criterion (FP-4): a measurement on another repo's toolchain is not a
  measurement of this commit.

## Sequencing

| order | row | why here | dep |
|---|---|---|---|
| 1 | FP-5 (stale OPEN + issue mapping) | minutes of work, removes a false signal from the board | — |
| 2 | FP-1 (#243) | makes every later gate run trustworthy on fresh trees | — |
| 3 | FP-2 group 3 (non-hangs only) | cheap greens; `thread_pin`'s own deadline can ride along | FP-1 for `ir_skeleton` |
| 4 | FP-2 group 1 (triage the four unrecorded) | decides whether "green" means anything | — |
| 5 | FP-6 #232 (verify/close), #239 | cheap correctness wins, one panic | — |
| 6 | FP-2 group 2 (`@str.N`, `%t3`, `StringData#`) | three codegen defects, shared instrumentation | 4 |
| 7 | FP-3 (nightly T1 + floor) | locks in the census permanently | FP-2 mostly green |
| 8 | FP-4 (#236 split) | needs a free hand in reclamation; land before #231-class fixes | 5 |
| 9 | FP-6 #231, #226, #241, #240 | deeper families, #226 is L | 8 |
| 10 | FP-7 decisions | asynchronous | owner |
