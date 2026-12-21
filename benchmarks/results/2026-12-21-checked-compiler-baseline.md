# Runtime baseline before checked operand changes

Measured on 21 December 2026 at `d6333372d` in a fresh local clone using
`cargo build --release` and `bash benchmarks/build_and_bench.sh --runtime`.
The harness used its default five paired samples, bound 50,000,000 and
accelerator bound 50,000 with BODYCOUNT=2048. It compared outputs at smoke
and timing bounds. C used `-O3 -march=native -ffp-contract=off`.
Ratios divide Briev time by C time. All 42 timed rows matched. Briev had
the lower mean in 25 and C in 17. One sample set cannot establish a
regression or a durable lead. Use interleaved reruns for individual claims.

The combined command exited unsuccessfully. Its last untimed row lacked
the Node dependency `koffi` in the clean checkout. After installing cached
`koffi@3.5.1` there, `bash benchmarks/build_and_bench.sh bridge_multi`
passed separately with matching Python and Node results. The table preserves
the first run. No speedup is attributed to the pending compiler changes.

| Benchmark | Briev | C | Ratio | Winner | Correct |
| --- | --- | --- | --- | --- | --- |
| ring_buffer | 0.052777s | 0.048336s | 1.0919x | C | MATCH |
| float_math | 0.042783s | 0.075061s | 0.5700x | Briev | MATCH |
| float_math_nonzero | 0.143750s | 0.161374s | 0.8908x | Briev | MATCH |
| sparse_dispatch | 0.049598s | 0.051681s | 0.9597x | Briev | MATCH |
| print_loop | 0.027796s | 0.052940s | 0.5251x | Briev | MATCH |
| nbody_newton | 4.037307s | 6.128727s | 0.6588x | Briev | MATCH |
| nbody_newton_accel | 1.242162s | 0.090272s | 13.7602x | C | MATCH |
| nbody_sqrt | 2.032093s | 2.760533s | 0.7361x | Briev | MATCH |
| nbody_sqrt_idio | 2.299158s | 1.885844s | 1.2192x | C | MATCH |
| fasta | 0.195760s | 0.291968s | 0.6705x | Briev | MATCH |
| fannkuch_redux | 0.058459s | 0.057746s | 1.0124x | C | MATCH |
| mandelbrot | 0.686439s | 0.630947s | 1.0880x | C | MATCH |
| kalman_filter_runtime | 0.416394s | 0.438474s | 0.9496x | Briev | MATCH |
| knucleotide | 0.183215s | 0.188495s | 0.9720x | Briev | MATCH |
| cancel_math | 0.048721s | 0.054971s | 0.8863x | Briev | MATCH |
| bit_clear | 0.000423s | 0.000245s | 1.7253x | C | MATCH |
| queue_drain | 0.025324s | 0.048101s | 0.5265x | Briev | MATCH |
| queue_drain_sym | 0.024519s | 0.045204s | 0.5424x | Briev | MATCH |
| queue_drain_idio | 0.176205s | 0.046131s | 3.8197x | C | MATCH |
| stack_push_pop | 0.018382s | 0.045410s | 0.4048x | Briev | MATCH |
| interval_step | 0.054299s | 0.054177s | 1.0023x | C | MATCH |
| telemetry_stream | 0.131577s | 0.153341s | 0.8581x | Briev | MATCH |
| pid_control | 0.305137s | 0.300697s | 1.0148x | C | MATCH |
| matrix_pipeline | 0.247551s | 0.230190s | 1.0754x | C | MATCH |
| accumulator_flush | 0.077826s | 0.130561s | 0.5961x | Briev | MATCH |
| sweep_sparse | 0.155891s | 0.152130s | 1.0247x | C | MATCH |
| sweep_mid | 0.139284s | 0.147829s | 0.9422x | Briev | MATCH |
| sweep_dense | 0.301743s | 0.317382s | 0.9507x | Briev | MATCH |
| sweep_arr | 0.303097s | 0.319023s | 0.9501x | Briev | MATCH |
| series_converge | 0.000221s | 0.000557s | 0.3958x | Briev | MATCH |
| global_lifetime | 0.023687s | 0.056112s | 0.4221x | Briev | MATCH |
| deep_recursion | 0.000334s | 0.000347s | 0.9626x | Briev | MATCH |
| arena_churn | 0.030547s | 0.091060s | 0.3355x | Briev | MATCH |
| linked_list | 0.928051s | 1.757975s | 0.5279x | Briev | MATCH |
| hash_ops | 0.776180s | 0.706644s | 1.0984x | C | MATCH |
| hash_ops_idio | 2.000721s | 0.731071s | 2.7367x | C | MATCH |
| enemy_swarm | 0.091946s | 0.110985s | 0.8285x | Briev | MATCH |
| recommender | 0.011771s | 0.010817s | 1.0883x | C | MATCH |
| ws_frame | 0.012485s | 0.011413s | 1.0939x | C | MATCH |
| fsm_dispatch | 0.141259s | 0.166836s | 0.8467x | Briev | MATCH |
| arena_bump | 0.376256s | 0.050152s | 7.5023x | C | MATCH |
| spsc_ring | 0.173627s | 0.078906s | 2.2004x | C | MATCH |
| bridge_glue | done |  |  |  | MATCH |
| bridge_multi | done |  |  |  | FAIL |
