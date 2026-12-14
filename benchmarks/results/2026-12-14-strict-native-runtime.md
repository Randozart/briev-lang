# Native runtime results under matching arithmetic

Run on 2026-12-14 from `2329c56b6` after a clean release compiler build.
Command `bash benchmarks/build_and_bench.sh --runtime`. Default bound
50,000,000, accelerator bound 50,000 with BODYCOUNT=2048, five paired
samples per timed row. The harness compared outputs at the smoke and
timed bounds before measuring child user CPU time. The C reference
used `-O3 -march=native -ffp-contract=off` with fast math disabled.

All 44 rows passed. Briev had lower mean CPU time in 26 of the 42 timed
comparisons. The queue drain result is output-correct and the separate
Memcheck reproduction still shows 152 bytes lost at exit. Keep these
ratios separate from the earlier provisional fast-math baseline.
See the [baseline](../../docs/plans/2026-12-14-205737-native-queue-and-measurement.md#baseline-at-9d30c8d5d)
and [validation plan](../../docs/plans/2026-12-14-223748-native-validation-recovery.md).

| Benchmark | Briev | C | Ratio | Winner | Correct |
| --- | --- | --- | --- | --- | --- |
| ring_buffer | 0.060159s | 0.055599s | 1.0820x | C | MATCH |
| float_math | 0.057825s | 0.079613s | 0.7263x | Briev | MATCH |
| float_math_nonzero | 0.151715s | 0.172217s | 0.8810x | Briev | MATCH |
| sparse_dispatch | 0.068521s | 0.053159s | 1.2890x | C | MATCH |
| print_loop | 0.027352s | 0.054119s | 0.5054x | Briev | MATCH |
| nbody_newton | 3.424919s | 6.149006s | 0.5570x | Briev | MATCH |
| nbody_newton_accel | 1.233099s | 0.091664s | 13.4523x | C | MATCH |
| nbody_sqrt | 2.022932s | 2.771194s | 0.7300x | Briev | MATCH |
| nbody_sqrt_idio | 2.124235s | 1.759813s | 1.2071x | C | MATCH |
| fasta | 0.201812s | 0.271556s | 0.7432x | Briev | MATCH |
| fannkuch_redux | 0.050658s | 0.054266s | 0.9335x | Briev | MATCH |
| mandelbrot | 0.627204s | 0.579411s | 1.0825x | C | MATCH |
| kalman_filter_runtime | 0.401925s | 0.433536s | 0.9271x | Briev | MATCH |
| knucleotide | 0.187259s | 0.185799s | 1.0079x | C | MATCH |
| cancel_math | 0.048745s | 0.064759s | 0.7527x | Briev | MATCH |
| bit_clear | 0.000212s | 0.000223s | 0.9508x | Briev | MATCH |
| queue_drain | 0.028341s | 0.047717s | 0.5939x | Briev | MATCH |
| queue_drain_sym | 0.027861s | 0.049505s | 0.5628x | Briev | MATCH |
| queue_drain_idio | 0.186469s | 0.054080s | 3.4480x | C | MATCH |
| stack_push_pop | 0.021965s | 0.049727s | 0.4417x | Briev | MATCH |
| interval_step | 0.051596s | 0.058027s | 0.8892x | Briev | MATCH |
| telemetry_stream | 0.130595s | 0.138138s | 0.9454x | Briev | MATCH |
| pid_control | 0.314337s | 0.316650s | 0.9927x | Briev | MATCH |
| matrix_pipeline | 0.248720s | 0.239284s | 1.0394x | C | MATCH |
| accumulator_flush | 0.101100s | 0.127619s | 0.7922x | Briev | MATCH |
| sweep_sparse | 0.154247s | 0.144850s | 1.0649x | C | MATCH |
| sweep_mid | 0.148286s | 0.143793s | 1.0312x | C | MATCH |
| sweep_dense | 0.310519s | 0.322678s | 0.9623x | Briev | MATCH |
| sweep_arr | 0.313160s | 0.323428s | 0.9683x | Briev | MATCH |
| series_converge | 0.000222s | 0.000340s | 0.6526x | Briev | MATCH |
| global_lifetime | 0.025065s | 0.055629s | 0.4506x | Briev | MATCH |
| deep_recursion | 0.000429s | 0.000527s | 0.8134x | Briev | MATCH |
| arena_churn | 0.031954s | 0.092279s | 0.3463x | Briev | MATCH |
| linked_list | 0.843874s | 1.603209s | 0.5264x | Briev | MATCH |
| hash_ops | 0.751054s | 0.683662s | 1.0986x | C | MATCH |
| hash_ops_idio | 1.952610s | 0.701555s | 2.7833x | C | MATCH |
| enemy_swarm | 0.096069s | 0.113512s | 0.8463x | Briev | MATCH |
| recommender | 0.013452s | 0.011883s | 1.1321x | C | MATCH |
| ws_frame | 0.013824s | 0.013706s | 1.0086x | C | MATCH |
| fsm_dispatch | 0.150646s | 0.157701s | 0.9553x | Briev | MATCH |
| arena_bump | 0.540803s | 0.058304s | 9.2756x | C | MATCH |
| spsc_ring | 0.173647s | 0.081886s | 2.1206x | C | MATCH |
| bridge_glue | done |  |  |  | MATCH |
| bridge_multi | done |  |  |  | PASS |
