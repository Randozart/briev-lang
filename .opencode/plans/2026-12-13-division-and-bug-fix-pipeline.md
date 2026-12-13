# Division semantics + open-bug closure (2026-12-13)

Follows `2026-12-13-float-division-ieee-plan.md` (float half, landed `b447109bf`).
This plan closes the integer half, corrects a SPEC sentence my Stage-0 experiment
falsified, fixes the last corpus compile failure, and re-runs the benchmark suite
to refresh the README showcase.

Owner confirmed all four stages in scope (2026-12-13). Order A → B → C → D.

## Why now

`b447109bf` removed the float division-by-zero check (2244 ms → 739 ms on
`nbody_newton`, identical output). Three things it exposed are still open:

1. Native integer `1 / 0` exits 0 with a junk byte while the interpreter raises
   `DivisionByZero` (BUGS.md 2026-12-13, first entry). Rule 5 divergence.
2. `spec/SPEC.md:1635` claims the link-time `-ffast-math` flag "does not relax
   emitted IR … so the precise default holds". Measured: `opt -passes=instcombine`
   folds nothing (240 → 240 divisions), while the full `clang -O3 -flto` link
   removes 218 of 240 — **identically with and without `-ffast-math`**. The flag
   is not the cause, so the conclusion does not follow.
3. `nbody_newton_soa` emits invalid IR (`PHI node entries do not match
   predecessors!`) — the last compile failure in the corpus.

## Invariants

1. **Integer div/rem by zero fails loudly in every execution mode.**
   Interpreter raises (already true), native traps, and a literal divisor of zero
   is rejected at compile time. Pinned by
   `tests/float_division_ieee.rs::integer_division_by_zero_fails_at_runtime` and
   `…::literal_zero_divisor_is_a_compile_error`.
2. **The integer guard never reaches float code.** Emitted float arithmetic
   contains no `fcmp oeq …, 0.0`. Pinned by
   `tests/float_division_ieee.rs::float_division_emits_no_zero_check_and_yields_infinity`
   (already green; re-run to prove no regression).
3. **A constant divisor still divides.** The emitter cannot see a register's
   value, so it emits the guard; the optimiser folds it (measured on
   `tests/float_division_ieee.rs::constant_divisor_still_divides`: the linked
   binary for `100 / 4` has no `idiv` and no trap branch — the whole division
   folds to 25). The invariant is the value plus "no guard compares a literal
   divisor", not the absence of the compare in unoptimised IR.
4. **No claim in SPEC exceeds its measurement.** Each numeric note names the
   experiment that produced it; the 2026-11-08 sentence is replaced by what the
   `opt -O3` experiment shows, including the name of the pass responsible. Pinned
   by review of the diff plus `tests/spec_consistency` (if a checker covers §2.4;
   otherwise recorded in the plan).
5. **The benchmark showcase is generated from a clean-commit run.** `RUNS.md` row
   without `-dirty`, README block re-derived by `scripts/readme_benchmarks.py`,
   `tests/readme_benchmarks.rs` + `tests/run_record.rs` green. Pinned by those two
   suites.
6. **Every gate lands with its disproof** (AGENTS Golden Rule 27): each new
   assertion is run once with the condition forced, and the observed failure is
   quoted in the commit message.
7. **Additive only**: no existing optimisation path is modified; the guard is a
   new helper called from the integer arms only.

## Stage A — integer division by zero

- **A1 Runtime.** New helper `LlvmContext::emit_int_div_guard(out, indent, ty,
  den)` emitting `icmp eq <ty> %den, 0` + `br` to a fresh trap block (`llvm.trap`
  then `unreachable`). Called from:
  - `emit_expr.rs` AST `BinaryOpKind::Div` integer arm (~13143),
  - `emit_expr.rs` AST `BinaryOpKind::Mod` arm (~13157),
  - the normalized integer path at `emit_expr.rs:12695` (`template_for_op` result),
  - `intrinsics.rs:4411` if it is a user-reachable division (probe first).
  Skips when the divisor is a literal integer ≠ 0.
- **A2 Compile time.** Typechecker diagnostic for integer `Div`/`Mod` whose RHS is
  the literal `0` — an error naming the fix, not a trap the optimiser may delete.
  Locate the frontend's const-fold for binops first; if none exists, the check sits
  in the expression walk.
- **A3 Gate.** Enable the commented integer arm in `tests/float_division_ieee.rs`
  (process must fail), add the compile-error arm and the constant-divisor arm.
  Register the suite (already in `QUICK_INTEGRATIONS`).

## Stage B — SPEC precision note

- **B1** Run `opt -O3 -S` on `/scratch/nbo2/{A,B}.ll`, diff which pass removes the
  divisions (`-print-changed` or bisect `-passes=`).
- **B2** If the removal is sound (hoisting/CSE/dead-path), rewrite SPEC:1635 to
  say what was measured. If it is an unsound FP fold, file a BUGS entry, stop
  before D (a benchmark number from an unsound transform is not a number).
- **B3 Gate**: the experiment's commands and outputs recorded in this plan.

## Stage B — result: the SPEC sentence stands, and two earlier claims were wrong

Commands (all on the hand-edited `/scratch/nbo2/{A,B}.ll`, `B` = A with the float
zero-checks deleted, byte-identical output at BOUND=10M):

```
opt -passes='default<O3>' -S B.ll -o B_o3.ll   #  240 -> 100 "= fdiv" lines
opt -passes='default<O2>' -S B.ll -o B_o2.ll   #  240 -> 100
opt -passes='default<O3>' -print-changed=quiet -filter-print-funcs=main ...
   # lane-weighted equivalents per dump: 120 -> ... -> 123 (SLPVectorizerPass
   # packs 4 lanes; no pass ever REMOVES a division)
objdump -d main:  A = 118 divss + 1 divps ; B = 22 divss + 25 divps (=122 lanes)
```

Findings, in order of how wrong my earlier reasoning was:

1. **No pass folds `x / (0.5*x)`.** Counting `divss|divsd` alone made 218
   divisions look removed. They are still there: `B`'s 25 `divps` are four-lane
   vector divisions, i.e. ~122 equivalent divisions against `A`'s 119. The work is
   identical; the *shape* is not.
2. **The 3.2× came from vectorisation and instruction count, not from deleting
   maths.** `A` emits 1464 instructions for `main`, `B` emits 669, and `A` never
   vectorises (one 4-lane op in 119). A compare+branch+`llvm.trap` block between
   every division breaks the straight-line region SLP needs, and the trap block
   is a branch target inside the loop body.
3. **So the earlier statement "an observed divisor cannot be algebraically
   simplified" (`b447109bf`, `163da1660`) is wrong** and is corrected here: what
   the guard blocks is vectorisation of the surrounding loop, not an algebraic
   fold. It is still a decisive argument against the guard — SLP licenses nothing
   about IEEE, it simply requires the region to be branch-free — but it is a
   different argument, and the honest one.
4. **SPEC §2.4 line 1635 is CORRECT as written** and is not changed: `B` and
   `B_nofast` (linked with and without `-ffast-math`) produce identical code (22
   scalar + 25 vector divisions in both), so the flag does not relax emitted IR
   that carries no fast-math flags. The sentence "so the precise default holds"
   survives because the transforms observed are IEEE-preserving (lane-wise
   vectorisation is semantics-preserving; no reassociation occurs).

Stage B therefore **changes no source**. The value is the disproof of my own
Stage-0 hypothesis — recorded because the wrong explanation ("the divisor cannot
be simplified") was about to enter the SPEC.

## Stage C — `nbody_newton_soa` invalid IR

- **C1** Reproduce: compile the fixture, capture the rejected module and the PHI
  diagnostics (`%cdl207`, preds `.cdb_165`/`divcont_2389` — note `divcont` was the
  float-div guard block name, so re-check after `b447109bf`).
- **C2** Minimal repro; fix the general cause (predecessor/PHI agreement), not the
  fixture.
- **C3 Gate**: `tests/benchmark_compile.rs` compiles it; a pinned regression test
  in `tests/` with the reduced repro.

## Stage C — result: diagnosed and pinned, not fixed (deliberately)

`nbody_newton_soa` is the last corpus program that fails to compile. The failure
has CHANGED shape since BUGS.md recorded it, and the recorded form was misleading:

```
llvm-as: assembly parsed, but does not verify as correct!
Instruction does not dominate all uses!
  %t2134 = fadd float %t2030, %t2125
  %t2181 = call i64 @print_float(ptr %state, float %t2134)
```

Mechanism, mapped from the emitted module:

- `main` is a counter loop (`.cdb_165` body, `.cdg_165` guard, `.cdl_165` latch);
- the loop body computes `%t2134 = fadd …` and stores it to a state slot
  (`store float %t2134, ptr %cms2138`);
- `.cdg_165` (inside the loop) prints it — legal;
- `.cde_165`, the post-loop block, prints the SAME register — and `.cde_165` is
  reached from the header, which never passes through the body's definition. It
  must instead reload the state slot it just wrote.

That is exactly the class `counter.rs:983` already names ("the post-hoist (.cde_
block) reads body let-locals … whose SSA registers live in .cdb_ and do NOT
dominate .cde_"), and its existing remedy is `pending_post_hoist` +
`collect_swan_song_locals` (`counter.rs:1654`), which allocates ENTRY-block
allocas for identifiers the post-hoist mentions. It does not catch this program:
the post-hoist references a computed float expression, not an identifier, so the
collector finds nothing to route through an alloca.

**Discriminator run first (Golden Rule 27 discipline — is this mine?):** the SOA
program fails identically with the new integer guard commented out, so it is
pre-existing and unrelated to Stage A.

**Why it is not fixed here.** The fix belongs in the post-hoist/swan-song region —
the area that has already needed two targeted dominance repairs (2026-09-07
`.cde_` locals, 2026-09-23 PerFieldPhi). A general rule ("a post-hoist expression
whose operands were emitted in the body must be re-emitted or reloaded from its
state slot") needs the post-hoist to carry provenance of which region produced
each operand, which is a design change, not a patch. Doing it correctly is its own
workstream; doing it quickly here risks Stage D's suite, whose numbers depend on
this very loop family.

Recorded in BUGS.md with the verifier output, the mechanism, and the next probe
(what the `.cde_` emitter knows about the register's defining region). No red gate
is added: `nbody_newton_soa` is outside the harness list, and a gate that arrives
red trains people to ignore gates.

## Stage D — suite rerun + README

- **D1** Clean tree (the other session's `coll_scaffold.rs` /
  `string_concat_probe.ir.skeleton` must be resolved first — do not mix).
- **D2** `BENCH_REPS=1 bash benchmarks/build_and_bench.sh --runtime`.
- **D3** `python3 scripts/readme_benchmarks.py`; `bash scripts/gate.sh quick`.
- **D4 Gate**: `tests/readme_benchmarks.rs`, `tests/run_record.rs`,
  `tests/float_division_ieee.rs` green; suite success = no regression vs the
  pre-2026-11-14 ratios for float benchmarks (`nbody_newton` ≤ 0.73× of C).

## Named tests

| test | proves |
|---|---|
| `float_division_ieee::integer_division_by_zero_fails_at_runtime` | Invariant 1 (native) |
| `float_division_ieee::literal_zero_divisor_is_a_compile_error` | Invariant 1 (compile time) |
| `float_division_ieee::constant_divisor_emits_no_guard` | Invariant 3 |
| `float_division_ieee::float_division_emits_no_zero_check_and_yields_infinity` | Invariant 2 (no regression) |
| `division_semantics_tests::*` (interpreter unit tests) | Invariant 1 (interpreter) |
| `benchmark_compile` | Stage C |
| `readme_benchmarks` + `run_record` | Invariant 5 |

## Stage D — result

Run in a dedicated worktree (`git worktree add --detach /scratch/briev-builds/bench-d
<sha>`) because the shared worktree had another session's edits in
`src/backend/llvm/coll_scaffold.rs` and `benchmarks/RUNS.md`; a suite measured over
foreign edits is not a measurement of this commit.

`BENCH_REPS=1 bash benchmarks/build_and_bench.sh --runtime`, machine otherwise
idle:

| | Briev | C | ratio |
|---|---|---|---|
| `nbody_newton` | 3.5717 s | 5.5519 s | **0.64x (Briev ahead)** |
| `float_math` | 0.0440 s | 0.0422 s | 1.04x |
| `nbody_sqrt` | 1.9563 s | 2.4258 s | 0.81x |
| `kalman_filter_runtime` | 0.4035 s | 0.1909 s | 2.11x |
| `matrix_pipeline` | 0.2507 s | 0.4730 s | 0.53x |

All 46 benchmarks build (0 build failures — the first run had 5 link failures from
a shared FFI-cache race with a concurrent build, and one real failure: `hash_ops`
emitted invalid IR until the guard learned to move `cur_block`). The only failure
is `nbody_newton_accel` timing out at the 120 s cap, the known open bug.

Success criterion met: `nbody_newton` is at 0.64x of C, i.e. **faster than C**, not
merely "improved" — and this is the harness's own measurement, not an ad-hoc one.

Two measurement lessons, both recorded because they nearly produced a false claim:

1. **A concurrent `cargo build` inflated the first run's Briev times by 3.3x**
   (11.55 s for a binary that measures 3.57 s alone), turning a win into "2.04x
   slower". The results file for that run is kept unedited as the pre-change
   record; the published file is separate and states the machine was quiet.
2. **`readme_benchmarks.py` requires a markdown table**, not the harness's
   box-drawing output: it reported "only 0 table rows, floor 8" for the raw table,
   which is exactly the positive-floor behaviour that gate is supposed to have.

## Outcome

| commit | what |
|---|---|
| `8838e8bfe` | integer division guard (runtime) + literal-zero rejection (compile time) + 4 gate arms + disproofs |
| `c8cfe6176` | Stage B disproof: the float guard blocked vectorisation, not a fold; SPEC stands |
| `1e0b09c46` | corrected mechanism in SPEC/emitter/interpreter; Stage C diagnosis in BUGS.md |
| `b901da4e8` | the guard moves `cur_block` — `hash_ops` emitted invalid IR until it did |
| `8b0ced007` | benchmark showcase from the clean-worktree run |
| `80d3432b1` | Stage D record |
| `65166507c` | float-division expectations in `cli_args_test` (main had been red since `b447109bf`) |

Final `bash scripts/gate.sh quick --timeout-seconds 3200`: **pass, 4476/4476, 0
failed, 3 excluded**. Suite: 46/46 benchmarks build, `nbody_newton` 0.64x of C.

Three things this arc found that were not the work it set out to do, and are worth
more than the feature:

1. **Main was red.** `tests/cli_args_test.rs` still asserted SIGILL for float
   division by zero after `b447109bf` changed the rule. The per-commit checklist
   had been run on the *targeted* suites, which is exactly how a red test survives
   a "green" commit — the gate is the thing that catches it, and the gate must be
   run on the shared tree, not only on a clean worktree.
2. **A gate run is not valid over another session's tree.** The first quick-gate
   attempt died on `ENOSPC` (`/scratch` 100% full) and the suite's first run
   reported a concurrent `cargo build` as a 3.3x compiler regression. Both are
   measurements of the machine, not of the code.
3. **The guard had to move `cur_block`.** A helper that opens a basic block owes
   the emitter the fact that it did. This is Golden Rule 26 applied to control
   flow, and the suite's build step found it before any showcase published a
   number.

Open, recorded, not fixed here: `nbody_newton_soa`'s post-loop dominance bug
(BUGS.md, with the mechanism and next probe); `arg_float` dropping the sign of
`-0`; the `tier1_corpus_reports_stdout_drift` parallel flake.

## Postscript: a stale failure report, checked rather than believed

A background suite job finished (exit 124, timeout-killed) reporting six
benchmarks that "no longer build": `nbody_sqrt_idio`, `sweep_sparse`, `sweep_arr`,
`hash_ops`, `hash_ops_idio`, `ws_frame`. All six build at HEAD (`8e6ea65db`),
re-checked individually. The report is from the window before `b901da4e8` — when
`hash_ops` really did emit invalid IR — overlapping the period when `/scratch` was
100 % full and any link step could fail for want of disk. Its log is not in
`benchmarks/RUNS.md` for that run, which is itself the lesson: a job that is killed
by a timeout reports whatever it had reached, and the run register is the only
place where "this failed" means "this failure was adjudicated".

Nothing to fix. Recorded so the next reader does not chase six benchmarks that
build.
