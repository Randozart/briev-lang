# Benchmark Runbook

Run this before and after LLVM backend changes to detect regressions.

## Prerequisites

- Baseline worktree at `../briev-compiler-baseline` (locked to
  `compiler-baseline-2026-10-23-tail-loop`, commit `42279aaf`; see
  `benchmarks/BASELINE.lock`)
- Both worktrees built with `cargo build --release`
- Python 3 for the output comparator, statistics and bridge scripts
- Node.js and the `koffi` package only for the optional Node lane of
  `bridge_multi`; without them that lane reports `UNAVAILABLE` (the row does
  not print `PASS`). The Python and shell bridge lanes use the artifacts built
  by `make -C benchmarks/multi_lang`; `bridge_glue` uses
  `make -C benchmarks/bridge`.

## Steps

### 1. Build the baseline (first time only)

```bash
cd ../briev-compiler-baseline
cargo build --release
```

### 2. Build current

```bash
cargo build --release
```

### 3. Correctness check (fast — no timing)

```bash
bash benchmarks/build_and_bench.sh --correctness
```

`--correctness` re-runs existing compiled/custom artifacts and skips all
builds; run a normal build pass first when sources changed. It prints the
same output check for every row but records no ratios. Correctness-only rows
are also output-checked (without timing) in normal runs.

### 4. Runtime benchmarks (timed against C reference)

```bash
bash benchmarks/build_and_bench.sh --runtime
```

### 5. Compare against baseline

```bash
bash benchmarks/compare_baseline.sh <benchmark_name>
```

`compare_baseline.sh` verifies the locked baseline commit before timing. An
intentional alternate baseline requires `ALLOW_BASELINE_MISMATCH=1`.

## Policy

- **Timing model and reporting class.** A benchmark is `runtime` or
  `optimizer` for its timing model, and has exactly one reporting class:
  - `parity` (default): timed against a matched C reference; emits a user-CPU
    ratio and winner.
  - `native` (`queue_drain_idio`): timed Briev-only with no matched C
    reference; `Winner=native`, no ratio.
  - `correctness-only` (`deep_recursion`, `series_converge`, `bit_clear`):
    built and output-matched against the C reference at `BOUND=5` and the
    effective bound, but never timed; `Winner=correctness-only`,
    `Correct=MATCH`, no ratio. Geometry includes `CLASS=correctness-only`.
  - `bridge` (`bridge_glue`, `bridge_multi`): custom cross-language checks;
    `Winner=bridge` and `Correct` is `PASS`, `FAIL`, or `UNAVAILABLE`. A
    bridge script exits 0 only when its lane ran and matched; exit 77 means an
    optional prerequisite is unavailable; any other exit is `FAIL`. `PASS`
    requires every lane to run and match.
- **Fixed-work geometry.** Rows whose source fixes its workload and ignores
  `BOUND` (for example `ws_frame`) record `WORK=fixed(BOUND ignored)` instead
  of claiming an effective `BOUND`. The harness set and
  `tests/benchmark_compile.rs` must stay in sync; that test fails if they
  drift.
- Each timed row reports mean child user/system CPU and wall time; the
  Briev/C ratio and winner use user CPU. A zero user mean is `UNRESOLVED`
  (no ratio or winner). Per-row metadata records the effective geometry
  (`BOUND` or `WORK=fixed`, benchmark environment, repetitions, timeout cap,
  cross-reference, class), and exact Briev/C flags.
- If a benchmark fails correctness: **stop and fix** — the compiler is producing wrong output.
- If a benchmark is slower: **do not revert** — discuss the best codegen for that pattern.
  The DAG analysis and Memory by Proof system should inform the correct strategy.
- If a benchmark is faster: note it and move on.

## Common benchmarks

| Name | Category | Notes |
|------|----------|-------|
| `nbody_newton` | runtime | Gravity simulation, float-heavy |
| `mandelbrot` | runtime | Integer iteration, tight loop |
| `matmul` | runtime | Matrix multiply, memory-heavy |
| `sieve` | runtime | Prime sieve, branch-heavy |
| `xxhash` | runtime | Hash computation, ALU-heavy |

## Foreign-hardware lanes

- **Intel PTL / OpenVINO** (`benchmarks/intel_ptl/`): `run.sh` SSHes into the
  Panther Lake node, gates correctness first, and times OpenVINO GPU/CPU with
  the Briev collector (`lib/std/os/time.bv` + `lib/std/stats/histogram.bv`).
  Pattern + first-pass numbers:
  `benchmarks/results/2026-11-06-intel-ptl-first-pass.md`.
