---
schema: "codex-work-plan/v1"
created_at: "2026-12-24T08:07:00+01:00"
timezone: "Europe/Amsterdam"
status: "implemented"
baseline_commit: "9ef08370b"
supersedes: []
superseded_by: []
related:
  - "docs/plans/2026-12-24-075823-benchmark-validity-completion.md"
  - "docs/plans/2026-12-23-221840-benchmark-harness-validity.md"
  - "docs/plans/2026-12-23-221831-benchmark-workload-validity.md"
  - "docs/architecture/benchmark-strategy.md"
---

# WP-F — Harness classification, bridge reproducibility and reporting consistency

## Purpose

Close the harness-owned half of the 2026-12-24 benchmark-validity completion
plan: give non-timed rows an explicit correctness-only class, make the bridge
lanes fail honestly on mismatches or report unavailable prerequisites, and
make per-row geometry/verdict reporting match what the harness actually did.

## Scope

Harness, bridge scripts and benchmark documentation only:
`benchmarks/build_and_bench.sh`, `benchmarks/multi_lang/*`,
`benchmarks/BUILD_AND_BENCH_RUNBOOK.md`, `docs/architecture/benchmark-strategy.md`,
`scripts/tests/test_native_benchmark.py`, and `tests/benchmark_compile.rs`.
Benchmark `.bv`/C workloads are owned by the parallel workload work packages;
this plan does not weaken or re-time them.

## Approach

1. Declare a `correctness-only` reporting class in `build_and_bench.sh` for
   `deep_recursion`, `series_converge`, and `bit_clear`. They are still built
   and output-checked against their C references at smoke and effective bounds,
   but never timed and never contribute a ratio/winner.
2. Declare the fixed-work set in the harness so `geometry` reports
   `WORK=fixed` for rows whose source ignores `BOUND` (`ws_frame` included)
   instead of claiming an effective `BOUND`. Keep that declaration pinned to
   `tests/benchmark_compile.rs` by a control.
3. Give bridge checks one consistent report shape: `PASS`, `UNAVAILABLE`, or
   `FAIL` in the Correct column and a `bridge` class in the Winner column; no
   `done` placeholder in the Briev column. Exit code 77 from a bridge script
   means an optional prerequisite is unavailable; mismatches exit nonzero and
   produce `FAIL`.
4. Make `bench_multi_lang.py`, `bench_node.mjs` and `bench_shell.sh` return
   honest statuses: nonzero on mismatch, 77 with an explicit `UNAVAILABLE`
   message when `koffi`, Node, or the built `.so`/shim is missing, and no
   silent pass when a prerequisite is absent.
5. Document the classes, prerequisites, exit-code convention, and `/fixed/`
   reporting in the runbook and benchmark strategy.

## Alternatives and tradeoffs

- Removing non-timed rows from the list would hide compile/correctness work;
  rejected in favour of a checked, non-ratio class.
- Marking a missing Node/koffi lane as PASS would keep the suite green but
  misstate what was exercised; UNAVAILABLE keeps the distinction visible and
  non-fatal because the prerequisite is optional.
- Using an ad hoc `SKIP` string would collide with the failure handling that
  treats unknown verdicts as build failures; an explicit `UNAVAILABLE` is
  accepted only for optional bridge prerequisites.

## Affected contracts and documentation

- `benchmarks/BUILD_AND_BENCH_RUNBOOK.md`: categories, prerequisites, exit
  statuses, correctness-only and native-only behaviour.
- `docs/architecture/benchmark-strategy.md`: reporting classes alongside the
  runtime/optimizer timing model, fixed-work geometry, bridge prerequisites.
- Harness/test comments record why each class exists and the pattern it
  targets.

## Verification

- Python harness controls (`python3 -m unittest discover -s scripts/tests -p 'test_*.py'`)
  with new cases for correctness-only no-timing/mismatch, fixed-work geometry,
  bridge PASS/FAIL/UNAVAILABLE, and bridge_multi lane aggregation.
- `tests/benchmark_compile.rs` positive-floor gates, extended to pin the
  correctness-only and fixed-work declarations against the benchmark list and
  files.
- `cargo fmt --all -- --check`; focused `cargo test --test benchmark_compile`;
  `bash scripts/gate.sh quick` plus the complementary conformance selection;
  targeted correctness-mode runs for the changed bridge rows and one
  correctness-only row.

## Implementation and results (2026-12-24)

- **Harness classification**: `benchmarks/build_and_bench.sh` now declares
  `BENCH_CORRECTNESS_ONLY` (`deep_recursion`, `series_converge`, `bit_clear`)
  and `BENCH_FIXED_WORK` (the seven fixed-work rows, including `ws_frame`).
  Correctness-only rows run `check_pair` at `BOUND=5` and the effective bound,
  record `Winner=correctness-only` and `MATCH`, and never invoke the timer.
  Fixed-work rows record `WORK=fixed(BOUND ignored)` instead of a false
  effective `BOUND`.
- **Bridge verdicts**: `bridge_glue` and `bridge_multi` now report
  `Winner=bridge` and `Correct=PASS|FAIL|UNAVAILABLE`; the `done` placeholder
  is gone. Exit 0 = lane ran and matched, 77 = optional prerequisite
  unavailable, anything else = FAIL. `UNAVAILABLE` is visible in the summary
  and counted in the run log, without turning an optional prerequisite into a
  suite failure. `PASS` requires every bridge lane to run and match.
- **Bridge scripts/reproducibility**: `bench_multi_lang.py`,
  `bench_node.mjs`, `bench_shell.sh` and `bench_glue_cross.py` now exit
  nonzero on mismatch and 77 with an explicit `UNAVAILABLE` message when
  artifacts or Node/`koffi` are missing. The multi-lang and bridge Makefile
  compiler defaults now name the existing `target/release/brievc` binary.
- **Docs**: `benchmarks/BUILD_AND_BENCH_RUNBOOK.md` and
  `docs/architecture/benchmark-strategy.md` describe the timing-model /
  reporting-class split, fixed-work geometry, bridge prerequisites and the
  exit-77 convention.
- **Controls**:
  - Python harness suite: 99/99 pass, including no-timing/2-invocation,
    correctness-only mismatch, fixed-work geometry, bridge PASS/FAIL/
    UNAVAILABLE, bridge_multi lane aggregation, and direct script
    missing-artifact/mismatch cases.
  - `cargo test --test benchmark_compile`: 4/4 pass; the new gate pins both
    harness declarations and asserts positive floors (three correctness-only
    rows, seven fixed-work rows, listed benchmarks with both `.bv` and `_c.c`).
  - Forced-failure disproof (restored immediately): removing
    `BENCH_CORRECTNESS_ONLY[bit_clear]=1` failed with
    `left: ["deep_recursion", "series_converge"]`; removing
    `BENCH_FIXED_WORK[ws_frame]=1` failed with `left` missing `ws_frame`.
  - Targeted harness runs: the three correctness-only rows match at the
    effective bound with no ratio and `CLASS=correctness-only`; `ws_frame`
    reports `WORK=fixed(BOUND ignored)`; `bridge_glue` passes with the built
    artifacts; `bridge_multi` reports `UNAVAILABLE` and exit 0 when Node/`koffi`
    is absent, and its Python and shell lanes pass when built; clean-checkout
    `--correctness` runs report built-artifact gaps as `UNAVAILABLE`.
  - `scripts/gate.sh quick`: pass, 4902/4902 tests
    (`target/gate-results/20261224T071901Z-58bfab27d145/manifest.json`).
  - Complementary conformance selection: 1 passed
    (nextest run `5c08c471-2218-4550-bd2c-d36de057e1ef`).
  - `cargo fmt --all -- --check`, `ruff check` on the changed Python files,
    `bash -n` and `praetor validate --warn --target tests` pass; `praetor` on
    `benchmarks` reports only the 11 pre-existing `rbv_ir_check.py` /
    `intel_ptl/harness.py` findings.
