# Runtime re-baseline — 2026-12-24 (benchmark-validity completion)

Clean detached worktree at `7f9e21fed55b5d3f2a4935cd3a564e64b3490251`
(same tree as `origin/main` at the time of the run).
`cargo build --locked --release --bin brievc`; then
`BENCH_REPS=5 bash benchmarks/build_and_bench.sh --runtime`.

The compiler binary was built from the clean worktree. The worktree's
`target/compiler-in-briv/` archives were copied from the same-commit release
build; the first campaign attempt omitted them, so `nbody_newton_accel`
failed to link its accel runtime and the suite recorded one `BUILD-FAIL`.
That attempt is preserved as `runtime-attempt1-missing-accel-archives.log`;
the successful campaign below reran the full runtime suite with the archives
present. All timed rows then built and matched.

## Environment

- Host: Intel(R) Xeon(R) CPU E5-2697A v4 @ 2.60GHz, 16 cores / 32 threads,
  Linux 7.3.5-2-cachyos x86_64
- rustc 1.94.1 (e408947bf 2026-03-25), cargo 1.94.1 (29ea6fb6b 2026-03-24),
  clang 23.1.5
- Compiler binary sha256:
  `9fc31c4a55b00dee69075c521d6ca44be0c590f9cd1f6d3352905b3fb1f7128d`
- Settings: default BOUND=50000000 (per-row overrides recorded below),
  five samples, mean child user CPU via `wait4`, C reference
  `-O3 -march=native -fno-fast-math -ffp-contract=off -lm`.
- Full log: `/home/randozart/.cache/briev-runtime-rebaseline-2026-12-24/`
- Run ended: 2026-12-24T09:20:56+01:00

### Host-load caveat

The host was not fully quiet: another session's Playwright smoke loop was
active (a headless Chromium renderer using about one logical CPU) and the
local VITRIOL server was resident; load average was about 5–6 on 32 logical
CPUs at the start. The ratio metric is child user CPU from `wait4`, measured
interleaved Briev/C per repetition, so scheduling waits do not inflate the
numerator directly; cache/frequency contention remains possible. Treat these
ratios as the new same-host baseline, and confirm close candidates with a
quiet-host paired A/B before claiming a win or regression. Absolute times
are new-host only and not comparable with earlier hosts.

## Results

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

Counts: **21 Briev wins, 17 C wins, 0 unresolved** across the 38 timed rows.
Three rows are correctness-only (`bit_clear`, `deep_recursion`,
`series_converge`) and are compiled/output-matched without a ratio;
`queue_drain_idio` is Briev-native (no C parity, PASS); `bridge_glue` PASS;
`bridge_multi` UNAVAILABLE (Node/koffi prerequisite absent on this host).

## C wins to investigate

- **Accelerator/lane:** `nbody_newton_accel` 11.44x — CPU lane only
  (`verdict=0`); directly comparable C reference, not device throughput.
- **Allocation / structures:** `arena_bump` 2.35x, `spsc_ring` 2.22x,
  `linked_list` 2.02x, `queue_drain` 1.23x, `stack_push_pop` 1.05x,
  `hash_ops_idio` 1.04x, `hash_ops` 1.03x.
- **Numeric / dispatch / iteration:** `nbody_sqrt_idio` 1.25x,
  `mandelbrot` 1.08x, `sparse_dispatch` 1.08x, `sweep_sparse` 1.08x,
  `ws_frame` 1.04x, `matrix_pipeline` 1.03x, `interval_step` 1.02x,
  `pid_control` 1.02x, `knucleotide` 1.001x.

## Benchmark-validity changes since the 2026-12-23 baseline

- `hash_ops_idio` now compares matched capacity `N` with the C reference
  mirroring the linear-probe/rehash path (1-byte C occupancy vs 8-byte Briev
  occupancy remains an explicit Briev target): 1.0388x C.
- `ring_buffer` is now BOUND-driven and symmetric dequeue+enqueue:
  0.9505x Briev.
- `global_lifetime` observes every stored slot (0.9086x Briev);
  `nbody_newton_accel` clamps `BODYCOUNT` and checksums every body (11.44x C,
  CPU lane); `ws_frame` uses a non-cancelling checksum (1.0428x C).
- `deep_recursion`, `series_converge`, and `bit_clear` are explicitly
  correctness-only (no misleading ratios).
- `linked_list`, `arena_bump`, `stack_push_pop`, and `queue_drain_idio` carry
  the earlier observable-work repairs (`a9a8fcdd9`); `queue_drain_idio` is now
  native-only rather than compared against a counter-only C reference.
