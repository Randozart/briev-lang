# Batch 14 runtime comparison

Baseline 5569b76d9 and the [Batch 14 source](../../docs/plans/2026-12-22-190900-batch-fourteen.md)
were built in separate clean source trees with `cargo build --locked --release`.
Both used `bash benchmarks/build_and_bench.sh --runtime`. Times are mean
child user CPU seconds over five samples. Ratios divide Briev by C.
All timed cases matched at the harness bounds. These are provisional
measurements on a shared machine. Baseline timing overlapped other builds.
Both trees used cached Koffi 3.5.1 for the untimed bridge. The suite
checks runtime behavior. These shared-host ratios do not isolate the
effect of a compiler change.

| Program | Baseline Briev | C | Ratio | Batch 14 Briev | C | Ratio | Checks |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| ring_buffer | 0.045186s | 0.046186s | 0.9783x | 0.048872s | 0.049820s | 0.9810x | MATCH / MATCH |
| float_math | 0.046063s | 0.073815s | 0.6240x | 0.042371s | 0.071855s | 0.5897x | MATCH / MATCH |
| float_math_nonzero | 0.141542s | 0.158930s | 0.8906x | 0.141314s | 0.160134s | 0.8825x | MATCH / MATCH |
| sparse_dispatch | 0.047197s | 0.045847s | 1.0294x | 0.059079s | 0.043783s | 1.3494x | MATCH / MATCH |
| print_loop | 0.025432s | 0.045344s | 0.5609x | 0.025250s | 0.046231s | 0.5462x | MATCH / MATCH |
| nbody_newton | 4.439046s | 6.427504s | 0.6906x | 4.010805s | 6.104724s | 0.6570x | MATCH / MATCH |
| nbody_newton_accel | 1.687872s | 0.108843s | 15.5074x | 1.196016s | 0.096825s | 12.3524x | MATCH / MATCH |
| nbody_sqrt | 2.237013s | 3.007229s | 0.7439x | 2.006964s | 2.747414s | 0.7305x | MATCH / MATCH |
| nbody_sqrt_idio | 2.520916s | 2.325608s | 1.0840x | 2.113052s | 1.771752s | 1.1926x | MATCH / MATCH |
| fasta | 0.203469s | 0.297263s | 0.6845x | 0.199184s | 0.252609s | 0.7885x | MATCH / MATCH |
| fannkuch_redux | 0.072162s | 0.072264s | 0.9986x | 0.048295s | 0.047805s | 1.0102x | MATCH / MATCH |
| mandelbrot | 0.709164s | 0.687389s | 1.0317x | 0.615083s | 0.579681s | 1.0611x | MATCH / MATCH |
| kalman_filter_runtime | 0.412806s | 0.467970s | 0.8821x | 0.400145s | 0.426200s | 0.9389x | MATCH / MATCH |
| knucleotide | 0.190494s | 0.197843s | 0.9629x | 0.186044s | 0.180813s | 1.0289x | MATCH / MATCH |
| cancel_math | 0.058849s | 0.053431s | 1.1014x | 0.047736s | 0.054545s | 0.8752x | MATCH / MATCH |
| bit_clear | 0.000351s | 0.000289s | 1.2123x | 0.000563s | 0.000232s | 2.4305x | MATCH / MATCH |
| queue_drain | 0.125746s | 0.092433s | 1.3604x | 0.076866s | 0.065410s | 1.1751x | MATCH / MATCH |
| queue_drain_sym | 0.031966s | 0.073393s | 0.4355x | 0.026058s | 0.041813s | 0.6232x | MATCH / MATCH |
| queue_drain_idio | 0.171450s | 0.053075s | 3.2304x | 0.176227s | 0.043432s | 4.0575x | MATCH / MATCH |
| stack_push_pop | 0.027426s | 0.048450s | 0.5661x | 0.020350s | 0.044603s | 0.4562x | MATCH / MATCH |
| interval_step | 0.063100s | 0.063118s | 0.9997x | 0.050196s | 0.050241s | 0.9991x | MATCH / MATCH |
| telemetry_stream | 0.132581s | 0.164049s | 0.8082x | 0.130116s | 0.142553s | 0.9128x | MATCH / MATCH |
| pid_control | 0.307406s | 0.299333s | 1.0270x | 0.310074s | 0.309554s | 1.0017x | MATCH / MATCH |
| matrix_pipeline | 0.249074s | 0.231682s | 1.0751x | 0.249172s | 0.230762s | 1.0798x | MATCH / MATCH |
| accumulator_flush | 0.097715s | 0.147268s | 0.6635x | 0.074764s | 0.123747s | 0.6042x | MATCH / MATCH |
| sweep_sparse | 0.154542s | 0.145500s | 1.0621x | 0.154643s | 0.148129s | 1.0440x | MATCH / MATCH |
| sweep_mid | 0.142973s | 0.156712s | 0.9123x | 0.141361s | 0.147353s | 0.9593x | MATCH / MATCH |
| sweep_dense | 0.306981s | 0.315691s | 0.9724x | 0.304186s | 0.315938s | 0.9628x | MATCH / MATCH |
| sweep_arr | 0.304618s | 0.314551s | 0.9684x | 0.308427s | 0.316245s | 0.9753x | MATCH / MATCH |
| series_converge | 0.000111s | 0.000348s | 0.3182x | 0.000119s | 0.000343s | 0.3460x | MATCH / MATCH |
| global_lifetime | 0.024704s | 0.060917s | 0.4055x | 0.022970s | 0.057384s | 0.4003x | MATCH / MATCH |
| deep_recursion | 0.000233s | 0.000277s | 0.8392x | 0.000115s | 0.000225s | 0.5133x | MATCH / MATCH |
| arena_churn | 0.035468s | 0.057420s | 0.6177x | 0.030631s | 0.057283s | 0.5347x | MATCH / MATCH |
| linked_list | 1.066723s | 2.181183s | 0.4891x | 0.800793s | 1.546291s | 0.5179x | MATCH / MATCH |
| hash_ops | 1.210911s | 1.029398s | 1.1763x | 0.677457s | 0.662555s | 1.0225x | MATCH / MATCH |
| hash_ops_idio | 2.769595s | 0.873092s | 3.1722x | 1.928866s | 0.683852s | 2.8206x | MATCH / MATCH |
| enemy_swarm | 0.112719s | 0.124948s | 0.9021x | 0.091358s | 0.105654s | 0.8647x | MATCH / MATCH |
| recommender | 0.011832s | 0.011721s | 1.0095x | 0.011715s | 0.011635s | 1.0068x | MATCH / MATCH |
| ws_frame | 0.016751s | 0.014527s | 1.1531x | 0.012648s | 0.009937s | 1.2729x | MATCH / MATCH |
| fsm_dispatch | 0.171043s | 0.246949s | 0.6926x | 0.141692s | 0.153420s | 0.9236x | MATCH / MATCH |
| arena_bump | 0.371024s | 0.051887s | 7.1507x | 0.363295s | 0.051069s | 7.1138x | MATCH / MATCH |
| spsc_ring | 0.258240s | 0.099429s | 2.5972x | 0.167134s | 0.069425s | 2.4074x | MATCH / MATCH |
| bridge_glue | done |  |  | done |  |  | MATCH / MATCH |
| bridge_multi | done |  |  | done |  |  | PASS / PASS |

Of 42 timed rows, 24 favored Briev and 18 favored C.

## Largest observed ratios

- nbody_newton_accel (12.3524×)
- arena_bump (7.1138×)
- queue_drain_idio (4.0575×)
- hash_ops_idio (2.8206×)
- bit_clear (2.4305×)
- spsc_ring (2.4074×)
- sparse_dispatch (1.3494×)
- ws_frame (1.2729×)

For 41 of 42 timed rows both LLVM and native binaries were byte-identical
across revisions. Only nbody_newton_accel changed. A separate verbose
run at 2048 bodies and 50000 steps counted one probe before and two
after. Both candidate probes selected CPU. The observed ratio is not
evidence of an acceleration gain.
