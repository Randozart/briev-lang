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

## Stage C — `nbody_newton_soa` invalid IR

- **C1** Reproduce: compile the fixture, capture the rejected module and the PHI
  diagnostics (`%cdl207`, preds `.cdb_165`/`divcont_2389` — note `divcont` was the
  float-div guard block name, so re-check after `b447109bf`).
- **C2** Minimal repro; fix the general cause (predecessor/PHI agreement), not the
  fixture.
- **C3 Gate**: `tests/benchmark_compile.rs` compiles it; a pinned regression test
  in `tests/` with the reduced repro.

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
