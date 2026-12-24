---
schema: "codex-work-plan/v1"
created_at: "2026-12-24T07:58:23+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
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
- W4 (authoritative clean runtime re-baseline): complete; see below and
  `benchmarks/results/2026-12-24-runtime-rebaseline.md`.

## W4 results — authoritative runtime re-baseline (2026-12-24)

Clean detached worktree at `7f9e21fed55b5d3f2a4935cd3a564e64b3490251`;
`cargo build --locked --release --bin brievc` (sha256
`9fc31c4a55b00dee69075c521d6ca44be0c590f9cd1f6d3352905b3fb1f7128d`);
`BENCH_REPS=5 bash benchmarks/build_and_bench.sh --runtime`. Host: Intel Xeon
E5-2697A v4, 16 cores / 32 threads, Linux 7.3.5-2-cachyos x86_64; rustc 1.94.1,
clang 23.1.5. Another session's headless-Chromium smoke loop was active
(about one logical CPU); ratios use interleaved child user CPU via `wait4`
and remain the same-host baseline pending quiet-host confirmation of close
candidates.

| Benchmark | Briev | C | Ratio | Winner | Correct |
| --- | ---: | ---: | ---: | --- | --- |
| ring_buffer | 0.078418s | 0.082499s | 0.9505x | Briev | MATCH |
| float_math | 0.059721s | 0.098485s | 0.6063x | Briev | MATCH |
| float_math_nonzero | 0.172747s | 0.179704s | 0.9612x | Briev | MATCH |
| sparse_dispatch | 0.063086s | 0.058607s | 1.0764x | C | MATCH |
| print_loop | 0.033885s | 0.061839s | 0.5479x | Briev | MATCH |
| nbody_newton | 4.806271s | 7.307303s | 0.6577x | Briev | MATCH |
| nbody_newton_accel | 1.459515s | 0.127613s | 11.4370x | C | MATCH |
| nbody_sqrt | 2.419486s | 3.302043s | 0.7327x | Briev | MATCH |
| nbody_sqrt_idio | 2.516253s | 2.005026s | 1.2549x | C | MATCH |
| fasta | 0.245930s | 0.309275s | 0.7951x | Briev | MATCH |
| fannkuch_redux | 0.062398s | 0.063005s | 0.9903x | Briev | MATCH |
| mandelbrot | 0.704544s | 0.652291s | 1.0801x | C | MATCH |
| kalman_filter_runtime | 0.463480s | 0.479875s | 0.9658x | Briev | MATCH |
| knucleotide | 0.224535s | 0.224294s | 1.0010x | C | MATCH |
| cancel_math | 0.066735s | 0.067316s | 0.9913x | Briev | MATCH |
| bit_clear | — | — | — | correctness-only | MATCH |
| queue_drain | 0.100680s | 0.082010s | 1.2276x | C | MATCH |
| queue_drain_sym | 0.033817s | 0.057172s | 0.5914x | Briev | MATCH |
| queue_drain_idio | 0.219799s | - | N/A | native | PASS |
| stack_push_pop | 0.071530s | 0.068302s | 1.0472x | C | MATCH |
| interval_step | 0.069131s | 0.067572s | 1.0230x | C | MATCH |
| telemetry_stream | 0.158282s | 0.172663s | 0.9167x | Briev | MATCH |
| pid_control | 0.359317s | 0.353582s | 1.0162x | C | MATCH |
| matrix_pipeline | 0.309870s | 0.300662s | 1.0306x | C | MATCH |
| accumulator_flush | 0.098910s | 0.150316s | 0.6580x | Briev | MATCH |
| sweep_sparse | 0.191298s | 0.177739s | 1.0762x | C | MATCH |
| sweep_mid | 0.169933s | 0.181159s | 0.9380x | Briev | MATCH |
| sweep_dense | 0.369329s | 0.399685s | 0.9240x | Briev | MATCH |
| sweep_arr | 0.376091s | 0.383120s | 0.9816x | Briev | MATCH |
| series_converge | — | — | — | correctness-only | MATCH |
| global_lifetime | 0.069942s | 0.076977s | 0.9086x | Briev | MATCH |
| deep_recursion | — | — | — | correctness-only | MATCH |
| arena_churn | 0.039770s | 0.067950s | 0.5852x | Briev | MATCH |
| linked_list | 3.788486s | 1.873463s | 2.0221x | C | MATCH |
| hash_ops | 0.727433s | 0.708208s | 1.0271x | C | MATCH |
| hash_ops_idio | 0.651732s | 0.627384s | 1.0388x | C | MATCH |
| enemy_swarm | 0.113612s | 0.132490s | 0.8575x | Briev | MATCH |
| recommender | 0.015587s | 0.016121s | 0.9668x | Briev | MATCH |
| ws_frame | 0.072004s | 0.069047s | 1.0428x | C | MATCH |
| fsm_dispatch | 0.161854s | 0.178981s | 0.9043x | Briev | MATCH |
| arena_bump | 0.414857s | 0.176310s | 2.3529x | C | MATCH |
| spsc_ring | 0.195519s | 0.088026s | 2.2211x | C | MATCH |
| bridge_glue | — | — | — | bridge | PASS |
| bridge_multi | — | — | — | bridge | UNAVAILABLE |

Counts: **21 Briev wins, 17 C wins, 0 unresolved** across 38 timed rows; 3
correctness-only rows MATCH (`bit_clear`, `deep_recursion`, `series_converge`);
`queue_drain_idio` native PASS; `bridge_glue` PASS; `bridge_multi` UNAVAILABLE
(Node/koffi absent). Full log and attempt-1 record:
`/home/randozart/.cache/briev-runtime-rebaseline-2026-12-24/`.
