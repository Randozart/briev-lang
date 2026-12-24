---
schema: "codex-work-plan/v1"
created_at: "2026-12-24T07:58:23+01:00"
timezone: "Europe/Amsterdam"
status: "in_progress"
baseline_commit: "5f8a6714c585d42c9f4a3b9659aed6e30e179cb7"
supersedes: []
superseded_by: []
related:
  - "docs/plans/2026-12-23-213002-runtime-rebaseline-and-c-parity.md"
  - "docs/plans/2026-12-23-221831-benchmark-workload-validity.md"
  - "docs/plans/2026-12-23-221840-benchmark-harness-validity.md"
  - "docs/architecture/benchmark-strategy.md"
---

# Benchmark validity completion and authoritative re-baseline

## Purpose

Finish the unresolved benchmark-validity items found by the 2026-12-23 audit,
then produce a clean runtime baseline on the new host so the next compiler
performance batch targets real, matched-work C losses rather than invalid
comparators.

## Scope

Benchmark workloads, C references, harness classification/documentation and
benchmark-local tests. Compiler changes are allowed only where a benchmark is
supposed to exercise an existing compiler guarantee (for example scheduled
free) and the emitted artifact proves the compiler is wrong; any such change
must remain general, with its own regression and proof-obligation record. No
language/Spec syntax change is planned. No benchmark may be weakened, no C
reference may be made deliberately slower, and no user strategy keyword may
be required.

## Work packages (parallel, disjoint files)

### W1 — Map/ring workload matching
- `hash_ops_idio_c.c`: align the C capacity with the Briev constructor's `N`
  (the source comment already says the reference should match N/rehash);
  preserve a strong C implementation (1-byte occupancy is allowed) and record
  the remaining occupancy-width difference as an explicit Briev target.
- `ring_buffer.bv` / `ring_buffer_c.c`: the current pair only enqueues; add a
  symmetric consumer/dequeue path so head/tail wrap and payload observation are
  real, with identical output and work on both sides. Update
  `ring_buffer_runtime` only if it shares the same source role.
- Verify at BOUND=5, a non-multiple bound, and 5M; inspect linked C/Briev work.

### W2 — Lifetime, all-body and non-cancelling observables
- `global_lifetime.bv` / `global_lifetime_c.c`: determine why the current
  Briev binary emits no scheduled free while C frees; if the general scheduler
  is missing the top-level Malloc-backed state shape, fix the compiler
  generally and prove the emitted free; otherwise adjust the workload so the
  intended scheduler guarantee is actually exercised. Do not claim a win by
  omitting C's free.
- `nbody_newton_accel.bv` / `nbody_newton_accel_c.c`: make every body's result
  observable (e.g. a matching aggregate checksum covering all `nb` bodies),
  add matching `nb <= MAXB` bounds handling, and verify Briev/C output at
  multiple geometries. Document whether the Briev lane is CPU fallback or a
  real accelerator dispatch; do not claim device throughput from a CPU number.
- `ws_frame.bv` / `ws_frame_c.c`: replace the cancelling XOR accumulation
  across an even number of identical passes with a non-cancelling checksum on
  both sides so payload-byte errors cannot cancel; preserve same corpus and
  validation count.
- `deep_recursion`, `series_converge`, `bit_clear`: classify as
  correctness-only (non-timed) rather than forcing a misleading timing ratio;
  preserve their correctness checks and document why.

### W3 — Harness classification and bridge reproducibility
- Add a clean, documented correctness-only benchmark category in the harness
  (or equivalent explicit declaration) for the three non-timed rows, so they
  are still compiled and output-checked without contributing C-parity ratios.
- Fix `bridge_multi` harness scripts so `MISMATCH` exits nonzero and missing
  optional Node/koffi prerequisites are reported as unavailable/skipped rather
  than a misleading PASS; document the prerequisite.
- Resolve `ws_frame` and `bridge_glue` verdict/reporting consistency and keep
  `benchmarks/BUILD_AND_BENCH_RUNBOOK.md` and
  `docs/architecture/benchmark-strategy.md` synchronized.
- Preserve existing `benchmark_compile` positive-floor gates and add controls
  for the new classification.

### W4 — Authoritative re-baseline (after W1–W3 integrate)

Use a clean detached worktree at the integrated commit, release build, and a
quiet host: run the standard runtime mode with five samples and default bounds
(or declared per-row bounds), capturing user/system/wall, geometry and flags.
All timed rows must be MATCH/PASS with no unresolved or build-failure rows;
separate correctness-only rows from the ratio table. Publish a new
`benchmarks/results/2026-12-24-runtime-rebaseline.md` and update the plan's
baseline table before any performance change. Absolute times are new-host
only; ratios are the comparison metric.

## Meaningful alternatives

- Removing difficult rows would make the suite pass by hiding work; instead
  repair symmetry or mark correctness-only with a documented reason.
- A matched-capacity C reference for `hash_ops_idio` preserves C's legitimate
  1-byte occupancy advantage; making C use 8-byte cells would weaken the
  reference and is rejected.

## Affected contracts and documentation

- `docs/architecture/benchmark-strategy.md`, `benchmarks/BUILD_AND_BENCH_RUNBOOK.md`.
- `benchmarks/results/2026-12-24-runtime-rebaseline.md`,
  `benchmarks/RUNS.md`, this plan and related prior plans.
- Compiler docs/rationale only if W2 exposes a real scheduled-free defect.

## Verification

- Focused W1/W2 builds and output comparisons at small/non-multiple and timed
  bounds, with linked IR/assembly checks that the advertised work is retained.
- Harness controls (`scripts/tests/test_native_benchmark.py`,
  `tests/benchmark_compile.rs`, and new category/bridge tests).
- `cargo fmt --all -- --check`; `bash scripts/gate.sh quick`; complementary
  conformance; `bash scripts/gate.sh full` before push.
- One clean runtime campaign only after integration; record every row's
  geometry and result and use no concurrent build/timing load.

## Status (2026-12-24)

- W1 (map/ring workload matching): integrated; see
  `docs/plans/2026-12-24-080800-map-ring-workloads-wp-d.md`.
- W2 (observable workloads): committed in `387100063`.
- W3 (harness classification and bridge honesty): committed in `8ccd987c3`.
- W4 (authoritative clean runtime re-baseline): pending integration gates.
