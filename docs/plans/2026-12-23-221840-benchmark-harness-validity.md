---
schema: "codex-work-plan/v1"
created_at: "2026-12-23T22:18:40+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "a30a38a2e748c8270c4ce1a918986e1a549151f6"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-23-213002-runtime-rebaseline-and-c-parity.md"]
---

# benchmark-harness-validity

## Purpose

Repair benchmark-harness measurements flagged by the 2026-12-23 validity audit: unresolved timing detection, empty-output correctness, per-row geometry/flags, and system/wall reporting.

## Approach and alternatives

Replace bc boolean and arithmetic decision paths with a tested Python statistics helper over user/system/wall timer samples; make the timer report wait4 user/system CPU plus monotonic wall time while retaining user CPU as the ratio basis; reject streams with no non-empty output; record effective bound/env/reps/cap and exact Briev/C flags per result row.

- Keeping bc arithmetic and only replacing the || comparison would preserve locale/shim fragility and leave zero-time winner comparisons dependent on the same tool. Using wall time as the ratio basis would change the established metric; report it diagnostically instead.

## Scope and documentation

Harness and its controls only: benchmarks/build_and_bench.sh, compare_output.py, a focused stats helper, scripts/tests/test_native_benchmark.py, tests/benchmark_compile.rs, and affected benchmark harness docs. No benchmark workloads or compiler codegen.

## Verification

- Run focused harness negative controls (including empty output, zero-user timing, normal timed run and failure paths), scripts/tests unittest discovery, benchmark_compile tests, and an actual short correctness/timed harness invocation. Review the generated rows for timing, geometry and flags.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-23T22:18:40+01:00 — Plan created before implementation.

## Baseline

- Commit `a30a38a2e748c8270c4ce1a918986e1a549151f6` (clean tree).
- `python3 -B -m unittest scripts/tests/test_native_benchmark.py -v`: 4 passed.
- Disproof of current gates: `benchmarks/compare_output.py` exits `0` for two
  empty files; the host `bc` shim returns no output for
  `1 == 0 || 0 == 0`, so the current unresolved guard evaluates false.
- The timer source reports only `ru_utime`; per-row results omit the effective
  bound/environment and compile/link flags.

## Affected contracts and documentation

- `benchmarks/build_and_bench.sh`: per-row timing/winner classification and
  emitted result metadata.
- `benchmarks/compare_output.py`: non-empty stream requirement for correctness.
- `benchmarks/bench_stats.py` (new): single owner of timer-sample aggregation
  and unresolved classification.
- `docs/architecture/benchmark-strategy.md` and
  `benchmarks/BUILD_AND_BENCH_RUNBOOK.md`: measurement and correctness contract.
- `scripts/tests/test_native_benchmark.py` and `tests/benchmark_compile.rs`:
  behavior controls for the changed harness.

- 2026-12-23T22:34:53+01:00 — Implemented the harness-validity fixes: compare_output.py rejects streams with no non-empty output; new bench_stats.py aggregates user/system/wall timer samples with decimal arithmetic and classifies zero-resolution user time as UNRESOLVED; build_and_bench.sh records effective bound/env/reps/cap/C-ref and exact Briev/C flags per row, reports all three clocks, and removes bc from decisions. Verification: benchmark harness controls 9/9 pass; full scripts unittest discovery 87/87 pass; benchmark_compile targeted cap test passed; actual temp-worktree ring_buffer run produced all three clocks plus geometry/flags; forced-zero timer control produced UNRESOLVED with no winner and exit 1. bash -n and ruff passed; Praetor target benchmarks reported no findings in the new file (11 pre-existing findings remain in rbv_ir_check.py and intel_ptl/harness.py). scripts/gate.sh quick was attempted and blocked before its library suite by a concurrent uncommitted WP-A compile error at src/hir/reclamation/graph.rs:304 (NodeSet::extend); failure is unrelated to these files.


## Integration follow-up (2026-12-24)

- `56cb1684a` adds a smoke-only `--allow-empty` path for BOUND=5 while keeping
  the timed bound strict, and makes `queue_drain_idio` native-only (no C build
  or ratio). `cc122a447` gives the periodic smoke/timed test a real CPU busy
  loop so its timed row cannot become UNRESOLVED.
- Final gates: Python harness controls 89/89, `benchmark_compile` 3/3,
  `bash scripts/gate.sh quick` 4901/4901, `bash scripts/gate.sh full` 5641
  passed / 24 skipped.
