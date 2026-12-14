# Runtime suite — 2026-12-13 (second run: IEEE float division)

when: 2026-12-13T16:05:00+01:00
commit: b901da4e8
machine: Intel(R) Xeon(R) CPU E5-1620 v4 @ 3.50GHz
repetitions: 1 (`BENCH_REPS=1`)
bound: 50000000 (the harness default); `nbody_newton_accel` at 50000
caps: `BENCH_TIME_CAP=120`

Run in a dedicated clean worktree at `b901da4e8`, with no other build or agent
running on the machine. The earlier file for this date keeps the pre-change
numbers and is not edited (a first attempt at this run reported `nbody_newton` at
2.04x; a concurrent cargo build was competing for the CPU, and the same binary
measures 3.57s — 0.64x — when the machine is quiet).

What changed: float division by zero is IEEE (`±inf`/`NaN`) with no compare-trap
before each division; integer division by zero traps at runtime and is rejected at
compile time for a literal divisor.

| Benchmark | Briev | C | Ratio | Winner | Correct |
|---|---|---|---|---|---|
| ring_buffer | 0.0648s | 0.0469s | 1.38x | C | MATCH |
| float_math | 0.0440s | 0.0422s | 1.04x | C | MATCH |
| float_math_nonzero | 0.1464s | 0.1471s | 1.00x | ~tie | MATCH |
| sparse_dispatch | 0.0772s | 0.0458s | 1.69x | C | MATCH |
| print_loop | 0.0251s | 0.0544s | 0.46x | Briev | MATCH |
| nbody_newton | 3.5717s | 5.5519s | 0.64x | Briev | MATCH |
| nbody_newton_accel | TIMEOUT | TIMEOUT | N/A | TIMEOUT | SKIP |
| nbody_sqrt | 1.9563s | 2.4258s | 0.81x | Briev | MATCH |
| nbody_sqrt_idio | 2.1754s | 2.6439s | 0.82x | Briev | MATCH |
| fasta | 0.2300s | 0.2610s | 0.88x | Briev | MATCH |
| fannkuch_redux | 0.0542s | 0.0639s | 0.85x | Briev | MATCH |
| mandelbrot | 0.6726s | 0.6356s | 1.06x | C | MATCH |
| kalman_filter_runtime | 0.4035s | 0.1909s | 2.11x | C | MATCH |
| knucleotide | 0.1879s | 0.1940s | 0.97x | Briev | MATCH |
| cancel_math | 0.0730s | 0.0577s | 1.27x | C | MATCH |
| bit_clear | 0.0005s | 0.0004s | 1.25x | C | MATCH |
| queue_drain | 0.0355s | 0.0400s | 0.89x | Briev | MATCH |
| queue_drain_sym | 0.0259s | 0.0515s | 0.50x | Briev | MATCH |
| queue_drain_idio | 0.0000s | 0.0663s | Briev wins (O(1) fold)x | Briev | MATCH |
| stack_push_pop | 0.0231s | 0.0459s | 0.50x | Briev | MATCH |
| interval_step | 0.0501s | 0.0594s | 0.84x | Briev | MATCH |
| telemetry_stream | 0.1263s | 0.1404s | 0.90x | Briev | MATCH |
| pid_control | 0.3122s | 0.3051s | 1.02x | C | MATCH |
| matrix_pipeline | 0.2507s | 0.4730s | 0.53x | Briev | MATCH |
| accumulator_flush | 0.1052s | 0.1227s | 0.86x | Briev | MATCH |
| sweep_sparse | 0.1518s | 0.1328s | 1.14x | C | MATCH |
| sweep_mid | 0.1458s | 0.2772s | 0.53x | Briev | MATCH |
| sweep_dense | 0.3018s | 0.3531s | 0.85x | Briev | MATCH |
| sweep_arr | 0.3018s | 0.3559s | 0.85x | Briev | MATCH |
| series_converge | 0.0000s | 0.0000s | N/Ax | — | MATCH |
| global_lifetime | 0.0263s | 0.1059s | 0.25x | Briev | MATCH |
| deep_recursion | 0.0000s | 0.0005s | Briev wins (O(1) fold)x | Briev | MATCH |
| arena_churn | 0.0533s | 0.0849s | 0.63x | Briev | MATCH |
| linked_list | 0.9474s | 1.7022s | 0.56x | Briev | MATCH |
| hash_ops | 0.8835s | 0.6996s | 1.26x | C | MATCH |
| hash_ops_idio | 1.9921s | 0.7885s | 2.53x | C | MATCH |
| enemy_swarm | 0.0866s | 0.1339s | 0.65x | Briev | MATCH |
| recommender | 0.0092s | 0.0127s | 0.72x | Briev | MATCH |
| ws_frame | 0.0142s | 0.0139s | 1.02x | C | MATCH |
| fsm_dispatch | 0.1336s | 0.1637s | 0.82x | Briev | MATCH |
| arena_bump | 0.5438s | 0.0478s | 11.38x | C | MATCH |
| spsc_ring | 0.1762s | 0.0669s | 2.63x | C | MATCH |
| bridge_glue | done |  |  |  | MATCH |
| bridge_multi | done |  |  |  | PASS |
