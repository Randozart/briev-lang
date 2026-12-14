# Runtime suite — 2026-12-13

when: 2026-12-13T09:34:09+01:00
commit: f72ce9704
machine: Intel(R) Xeon(R) CPU E5-1620 v4 @ 3.50GHz
repetitions: 1 (`BENCH_REPS=1`)
bound: 50000000 (the harness default)
caps: `BENCH_TIME_CAP=120` (one benchmark timed out and is recorded as such)

Produced by `bash benchmarks/build_and_bench.sh --runtime` on this machine, same
geometry and same C reference for every row. `nbody_newton_accel` timed out at the
120 s cap — recorded by the harness as a failure, not shown here as a number.

| Benchmark | Briev | C | Ratio | Winner | Correct |
|---|---|---|---|---|---|
| ring_buffer | 0.0434s | 0.0869s | 0.50x | Briev | MATCH |
| float_math | 0.0613s | 0.0638s | 0.96x | Briev | MATCH |
| float_math_nonzero | 0.1449s | 0.1424s | 1.02x | C | MATCH |
| sparse_dispatch | 0.0748s | 0.0427s | 1.75x | C | MATCH |
| print_loop | 0.0426s | 0.0468s | 0.91x | Briev | MATCH |
| nbody_newton | 11.5491s | 5.6695s | 2.04x | C | MATCH |
| nbody_newton_accel | TIMEOUT | TIMEOUT | N/A | TIMEOUT | SKIP |
| nbody_sqrt | 2.6783s | 2.6990s | 0.99x | Briev | MATCH |
| nbody_sqrt_idio | 3.0789s | 2.8016s | 1.10x | C | MATCH |
| fasta | 0.2007s | 0.2817s | 0.71x | Briev | MATCH |
| fannkuch_redux | 0.0559s | 0.0707s | 0.79x | Briev | MATCH |
| mandelbrot | 0.6786s | 0.6240s | 1.09x | C | MATCH |
| kalman_filter_runtime | 0.4128s | 0.1625s | 2.54x | C | MATCH |
| knucleotide | 0.1799s | 0.2289s | 0.79x | Briev | MATCH |
| cancel_math | 0.0537s | 0.0543s | 0.99x | Briev | MATCH |
| bit_clear | 0.0006s | 0.0005s | 1.20x | C | MATCH |
| queue_drain | 0.0294s | 0.0401s | 0.73x | Briev | MATCH |
| queue_drain_sym | 0.0372s | 0.0448s | 0.83x | Briev | MATCH |
| queue_drain_idio | 0.0000s | 0.0480s | Briev wins (O(1) fold)x | Briev | MATCH |
| stack_push_pop | 0.0190s | 0.0787s | 0.24x | Briev | MATCH |
| interval_step | 0.0628s | 0.0705s | 0.89x | Briev | MATCH |
| telemetry_stream | 0.1279s | 0.1762s | 0.73x | Briev | MATCH |
| pid_control | 0.3100s | 0.3030s | 1.02x | C | MATCH |
| matrix_pipeline | 0.2491s | 0.5033s | 0.49x | Briev | MATCH |
| accumulator_flush | 0.0981s | 0.1105s | 0.89x | Briev | MATCH |
| sweep_sparse | 0.1777s | 0.1345s | 1.32x | C | MATCH |
| sweep_mid | 0.1496s | 0.2781s | 0.54x | Briev | MATCH |
| sweep_dense | 0.2998s | 0.3730s | 0.80x | Briev | MATCH |
| sweep_arr | 0.3313s | 0.3593s | 0.92x | Briev | MATCH |
| series_converge | 0.0008s | 0.0005s | 1.60x | C | MATCH |
| global_lifetime | 0.0367s | 0.0525s | 0.70x | Briev | MATCH |
| deep_recursion | 0.0000s | 0.0000s | N/Ax | — | MATCH |
| arena_churn | 0.0310s | 0.0820s | 0.38x | Briev | MATCH |
| linked_list | 0.9156s | 1.8711s | 0.49x | Briev | MATCH |
| hash_ops | 0.9392s | 0.8032s | 1.17x | C | MATCH |
| hash_ops_idio | 2.0111s | 0.7290s | 2.76x | C | MATCH |
| enemy_swarm | 0.0983s | 0.0998s | 0.98x | Briev | MATCH |
| recommender | 0.0102s | 0.0081s | 1.26x | C | MATCH |
| ws_frame | 0.0149s | 0.0200s | 0.74x | Briev | MATCH |
| fsm_dispatch | 0.1319s | 0.1516s | 0.87x | Briev | MATCH |
| arena_bump | 0.5713s | 0.0735s | 7.77x | C | MATCH |
| spsc_ring | 0.1712s | 0.0676s | 2.53x | C | MATCH |
| bridge_glue | done |  |  |  | MATCH |
| bridge_multi | done |  |  |  | PASS |

Notes: ratios above 1.00 mean C is faster and are included deliberately. Seven
benchmarks fix their workload in the source and ignore `BOUND`. Timing model and cost
budget: `benchmarks/results/2026-12-12-runtime-cost-budget.md`.
