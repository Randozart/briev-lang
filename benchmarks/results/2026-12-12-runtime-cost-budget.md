# Runtime cost budget — measured 2026-12-12

**Why this exists:** `nbody_newton_accel` ran for hours (two orphans: 4:59:55 and
2:20:48), and the harness's `BENCH_BOUND` is a **step** count with one row for 48
benchmarks, so nothing bounded the suite's wall time. This file is the measurement
that replaces guessing about which benchmarks are slow.

**Method.** Every `BENCHMARKS` entry was run at `BOUND=1000` (with its own
`BENCH_ENV`) under a 25 s cap, timed with the harness's own timer (child user CPU).
Two adjustments, because a naive extrapolation is wrong:

1. **A benchmark that ignores `BOUND` cannot be extrapolated.** Seven do
   (`ring_buffer` hardcodes `const TOTAL: Int = 50000000`). For those the measured
   time IS the runtime, and multiplying it by 5000 overstates by four orders of
   magnitude — my first pass produced a fictitious "441 s" for `ring_buffer` this
   way.
2. `BENCH_BOUND` is used where present, else the sources' own default of
   `5_000_000`.

## Result: the suite is ~2 hours by DESIGN, not by accident

The first pass of this file extrapolated to a 5 000 000 default bound and reported
77 s. That was wrong twice: the harness's default is `BOUND:-50000000`
(`build_and_bench.sh:697`), and each benchmark is timed **5 repetitions × 2 binaries**
(`:707-719`). Corrected arithmetic, per single pass at 50 M steps:

| rank | benchmark | runtime / single pass | at 5 reps × 2 binaries |
|---|---|---|---|
| 1 | `nbody_sqrt_idio` | 60.1 s | 601 s |
| 2 | `nbody_newton` | 47.5 s | 475 s |
| 3 | `float_math` | 43.3 s | 433 s |
| 4 | `fannkuch_redux` | 40.8 s | 408 s |
| 5 | `hash_ops_idio` | 40.6 s | 406 s |
| 6 | `mandelbrot` | 37.7 s | 377 s |
| … | the tail | ≤ 35 s each | ≤ 350 s |
| **Σ** | 45 measured | **774 s** | **≈ 7 740 s ≈ 2.15 h** |

So the suite's two hours are not a mystery benchmark: they are
`45 benchmarks × 5 repetitions × 2 binaries × 50 M steps`. Every individual
benchmark is a legitimate 30–60 s run; the product is what costs. (Builds add on
top, and `nbody_newton_accel` adds an unbounded term — see B.)

The levers, in order of leverage:

1. **repetitions** — 5 → 3 saves 40 %, and the harness already tracks the minimum
   (`briev_min`), which is the statistic that matters for timing;
2. **the default bound** — 50 M is a choice, not a law; 10 M would keep every
   benchmark above 10 s and cut the suite to ~25 min;
3. a per-benchmark bound table filled from this measurement, for the ones where a
   shorter run is still representative.

## Two classes the harness does not handle

**A. Seven benchmarks ignore `BOUND`** — their workload is fixed in the source, so
the harness cannot scale them and cannot know their cost:

`ring_buffer`, `async_counters_idio`, `recommender`, `ws_frame`, `precompute_sum`,
`bit_clear`, `iir_filter`.

This is not a defect in the benchmarks (a fixed workload is a legitimate
benchmark), but it means `BENCH_BOUND` is inapplicable to them and the harness
needs a *time* cap for that class rather than a step bound.

**B. `nbody_newton_accel` times out even at `BOUND=1000`** (> 25 s), despite reading
`BOUND` and `BODYCOUNT` (`nbody_newton_accel.bv:18-19`). 1000 steps × 2048 bodies
is ~2e6 inner iterations and should be milliseconds, so the cost is not in the
step loop — the accel entry-loop path is the suspect. This is the benchmark whose
orphaned timers motivated this file; it needs its own diagnosis, and until then it
must not be in a timed suite.

## What this changes in the plan

- **Calibrated bounds are unnecessary.** No measured benchmark exceeds 6 s at its
  configured bound, so the step bounds that exist are fine; the missing piece is a
  **hard time cap** and **reaping the timer**, plus an explicit exemption for the
  fixed-work class and for `nbody_newton_accel` until it is understood.
- **`BENCH_BOUND` completeness is the wrong gate.** A better one is: every
  benchmark either obeys `BOUND` (step-bounded) or is listed as fixed-work with its
  measured runtime, and every timed run has a wall-clock cap regardless.
- **The showcase is closer than it looked**: 77 s of runtime means a complete
  timing run is cheap once the two outliers cannot hang it.
