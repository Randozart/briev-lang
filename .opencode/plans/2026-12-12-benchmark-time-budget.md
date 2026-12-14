# A time budget for the benchmark suite

**Date:** 2026-12-12
**Predecessor:** `BUGS.md` 2026-12-12 "`nbody_newton_accel` runs unbounded".
**Status:** ALL STAGES LANDED 2026-12-12/13. S1 (`benchmarks/results/2026-12-12-runtime-cost-budget.md`),
S2 (the harness change set), S3 (`tests/benchmark_compile.rs`: bounded-or-declared),
S4 (`benchmarks/results/2026-12-13-runtime-suite.md` + the generated README block).

**S4 result — the plan's payoff, and the cap proving itself.** A complete runtime run
at `BENCH_REPS=1` finished in ~26 min with **44 measured rows: 24 Briev-faster, 20
C-faster**, losses included (`nbody_newton` 2.04x, `sparse_dispatch` 1.75x). And
`nbody_newton_accel` hit `TIMEOUT (>120s at BOUND=50000)` while the suite
**completed** — the exact failure that used to cost hours, now one recorded row.

**Era note:** earlier S1/S2 text follows. 2026-12-12 (`benchmarks/results/2026-12-12-runtime-cost-budget.md`
and the harness change set). S3/S4 remain.

**What the measurement changed (see the results file).** The suite's ~2 h is
`45 benchmarks × 5 repetitions × 2 binaries × 50 M steps`, not one runaway
benchmark: every measured benchmark is a legitimate 30–60 s run per pass. Seven
benchmarks ignore `BOUND` entirely (fixed source workload), and
`nbody_newton_accel` exceeds 25 s at `BOUND=1000` — so it is not the step bound.

**What landed:** `BENCH_REPS` and `BENCH_TIME_CAP` knobs, every timer invocation
wrapped in `timeout` with a `TIMEOUT` row (never a fabricated number), the
fixed-work class documented beside the bound table, and a trap for best-effort child
cleanup.

**Invariant 3 did NOT hold as written, and the disproof is the record.** Two trap
formulations were tested by SIGTERMing a run mid-timer: `jobs -p` missed the timer
(it runs inside a command substitution), and `pkill -P $$` missed it too (the timer
is a grandchild through `timeout` and gets reparented). The real guarantee is the
cap: an orphan now lives at most `BENCH_TIME_CAP` seconds. Invariant 3 should be
restated as "an orphan is bounded by the cap", not "the trap reaps it".

---

## 1. What the harness actually does (read from the script)

| Fact | Where |
|---|---|
| `BENCH_BOUND[name]` supplies `BOUND=<steps>`; **only one entry exists** (`nbody_newton_accel=50000`) | `benchmarks/build_and_bench.sh:84,86` |
| `BENCH_ENV[name]` likewise has one entry (`BODYCOUNT=2048`) | `:84` |
| Every other benchmark runs with `BOUND=""`, so the program's own default applies — the sources show `5000000` in 47 places | `grep` of `benchmarks/*.bv` |
| The **correctness** pass is time-bounded: `timeout 10` | `:511,518,520` |
| The **timing** pass is NOT: `env BOUND=… "$TIMER_BIN" "$briev_bin"` | `:710,711` |
| `$TIMER_BIN` is a C program: one warmup fork+exec, then one measured fork+exec, reporting the child's **user CPU seconds** | `:386-427` |
| Nothing reaps the timer if the script is interrupted | — |

So the runtime of a benchmark is `bound × cost-per-step`, where `bound` is a
hand-set table with one row, and `cost-per-step` varies by three orders of
magnitude (`nbody_newton_accel`'s step is O(`BODYCOUNT`)=2048).

That is the whole defect: **a step bound is not a time budget, and the cost per
step is not in the table.** `nbody_newton_accel` at 50 000 × 2 048 ≈ 1e11
operations produces multi-hour timers, which is exactly what two orphans (4:59:55
and 2:20:48) demonstrated.

## 2. Which benchmarks are inordinately long — measure, don't infer

There is no trustworthy data today:

- the timing numbers are collected into an array and printed **only in the final
  summary**, which never printed, so the two interrupted runs left no per-benchmark
  times;
- the correctness pass runs at `BOUND=5` under `timeout 10`, which is far too small
  to discriminate;
- the bound table has one row, so "configured cost" is unknown for the other 47.

**Therefore the first stage is a measurement, not a fix.** It is cheap if done at a
small bound and extrapolated: per benchmark, run at `BOUND=1000` (with the
benchmark's own `BENCH_ENV`) under a hard `timeout`, record CPU seconds, derive
**ms per 1000 steps** and the **estimated seconds at the configured bound**. Most
benchmarks are linear in `bound`; `nbody_newton_accel` is linear in
`bound × BODYCOUNT` — both linear, so the extrapolation is sound and the measurement
costs a few seconds per benchmark instead of hours.

Output: `benchmarks/results/2026-12-12-runtime-cost-budget.md`, a table ranked by
estimated seconds, with the raw measurement beside it.

## 3. The fix — calibrated bounds, plus a hard cap

Two designs, and the trade-off is real:

**(A) Per-run time target** (hyperfine-style): pick `BOUND` per run so the measured
run takes ~500 ms. Every benchmark lands in a comparable window automatically.
*Cost:* the amount of work varies per machine, so a run no longer measures "time to
do N steps" but "steps per second" — the numbers stay comparable only if the
achieved bound is reported with them, and historical results are not comparable
because the bound changed.

**(B) Calibrated, recorded bounds** — *recommended*: measure once per benchmark
(the S1 table), set each `BENCH_BOUND` so the run lands near a target time (say
500 ms) **on the reference machine**, and commit the table. Runs then stay
work-comparable (the bound is fixed, as today), the suite's runtime is bounded by
construction, and the chosen bound carries its measured justification beside it in
the script — instead of being absent or hand-guessed.

Plus, regardless of A or B:

1. **A hard cap on the timing invocation** — `timeout` around the timer (or SO_-
   style rusage cap inside it), because a bound table can still be wrong, and a
   wrong row must cost one bounded row, not an afternoon. A capped run reports
   `TIMEOUT` in the summary row; it is never silently dropped.
2. **Reap the timer on exit** — `trap` on `INT TERM EXIT` killing the running
   timer's child. The orphan that stole a core for two hours today is the evidence.
3. **A completeness gate**: every benchmark in `BENCHMARKS` must have a recorded
   bound (or an explicit `EXEMPT` row with a reason). A new benchmark without one
   fails a test, not a run — the same shape as `tests/benchmark_compile.rs`.

## 4. Stages

| Stage | Work | Gate |
|---|---|---|
| **S1** | the measurement sweep above; write the cost-budget results file | the table exists, is ranked, and the floor is ≥ 40 benchmarks measured; `nbody_newton_accel` is visibly the outlier |
| **S2** | `trap` + `timeout` + `TIMEOUT` rows in the summary; `BENCH_BOUND` filled for every benchmark from S1; `BENCH_ENV` unchanged | the runtime suite completes end to end; total wall time recorded; no orphaned timers after an interrupted run (proven by interrupting one) |
| **S3** | the completeness test (`BENCHMARKS` ⊆ bounded ∪ exempt) | red when a bound is removed; green with the table |
| **S4** | the showcase (from the earlier plan): full run → results file → generated README block + staleness test | suite green in bounded time |

## Invariants

1. **No benchmark can run unbounded.** Every `BENCHMARKS` entry has a `BENCH_BOUND`
   row or an `EXEMPT` row with a reason. → `every_benchmark_has_a_time_budget`
2. **A wrong bound costs one row, not the suite.** A capped run reports `TIMEOUT`
   and the suite continues. → `a_timed_out_benchmark_is_reported_and_the_suite_continues`
3. **Interrupting the harness leaves nothing running.** → `interrupting_the_harness_reaps_the_timer`
   (SIGTERM the script, then assert no `briev_bench_timer` child survives)
4. **A bound is justified, not guessed.** Each row carries the measured time that
   chose it (a comment beside the entry, produced by S1). → reviewed by diff; the S1
   results file is the evidence
5. **Comparability is preserved.** The bound is fixed per benchmark across runs, so
   a ratio from today is comparable with tomorrow's. → the summary prints the bound
   used; the results file records it

## Verification

S1: the measurement itself (no code change beyond a new script or a `--cost-budget`
mode). S2/S3: `bash benchmarks/build_and_bench.sh --runtime` end to end, with the
wall time recorded in `benchmarks/RUNS.md` via the register wiring; an interrupted
run to prove invariant 3; `bash scripts/gate.sh quick --timeout-seconds 3200` for
the shell/test changes; `praetor`/`rustfmt` for the Rust test.

## Risks

| Risk | Mitigation |
|---|---|
| Extrapolated cost is wrong for a non-linear benchmark (early-exit loops) | S1 measures two bounds (e.g. 1000 and 10000) and compares; a non-linear benchmark is flagged and measured directly |
| Calibration on this machine mis-sizes another machine | the bound is a work amount, so a slower machine runs slower but still bounded; the hard cap is the backstop |
| Changing bounds breaks historical comparability | bounds are recorded in the results file; the plan says explicitly which old numbers are not comparable |
| The `trap` interferes with the harness's own exit codes | trap only kills children, then `exit` with the original status |

## Out of scope

The GPU benchmark families (`--optimizer` mode, `accel_*`), and `nbody_newton_soa`'s
invalid-IR defect (`BUGS.md`, outside the harness's list).
