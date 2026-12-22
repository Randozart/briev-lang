# Batch 16 runtime comparison

Baseline f1913d008 and the [Batch 16 source](../../docs/plans/2026-12-22-223031-batch-sixteen.md)
were built in separate clean source trees with `cargo build --locked --release`.
Both used `bash benchmarks/build_and_bench.sh --runtime`. Times are mean
child user CPU seconds over five samples. Ratios divide Briev by C.
All timed cases matched at the harness bounds. These are provisional
measurements on a shared machine. Both trees used cached Koffi 3.5.1 for
the untimed bridge. The suite checks runtime behavior. These shared-host
ratios do not isolate the effect of a compiler change.

| Program | Baseline Briev | C | Ratio | Batch 16 Briev | C | Ratio | Checks |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| ring_buffer | 0.056440s | 0.052889s | 1.0671x | 0.079585s | 0.076094s | 1.0459x | MATCH / MATCH |
| float_math | 0.042244s | 0.073402s | 0.5755x | 0.045251s | 0.084999s | 0.5324x | MATCH / MATCH |
| float_math_nonzero | 0.146518s | 0.160587s | 0.9124x | 0.153351s | 0.182028s | 0.8425x | MATCH / MATCH |
| sparse_dispatch | 0.049112s | 0.043266s | 1.1351x | 0.082438s | 0.078461s | 1.0507x | MATCH / MATCH |
| print_loop | 0.027302s | 0.048515s | 0.5628x | 0.038448s | 0.080402s | 0.4782x | MATCH / MATCH |
| nbody_newton | 4.299992s | 6.386683s | 0.6733x | 5.090763s | 6.964509s | 0.7310x | MATCH / MATCH |
| nbody_newton_accel | 2.101735s | 0.130448s | 16.1116x | 2.211465s | 0.123136s | 17.9595x | MATCH / MATCH |
| nbody_sqrt | 2.465966s | 3.113909s | 0.7919x | 2.544103s | 3.088418s | 0.8238x | MATCH / MATCH |
| nbody_sqrt_idio | 2.639373s | 2.364204s | 1.1164x | 2.947840s | 2.429845s | 1.2132x | MATCH / MATCH |
| fasta | 0.205417s | 0.325724s | 0.6306x | 0.201795s | 0.320219s | 0.6302x | MATCH / MATCH |
| fannkuch_redux | 0.082703s | 0.079437s | 1.0411x | 0.081675s | 0.078938s | 1.0347x | MATCH / MATCH |
| mandelbrot | 0.793984s | 0.753481s | 1.0538x | 0.787999s | 0.737972s | 1.0678x | MATCH / MATCH |
| kalman_filter_runtime | 0.461665s | 0.515760s | 0.8951x | 0.460434s | 0.512082s | 0.8991x | MATCH / MATCH |
| knucleotide | 0.204098s | 0.216868s | 0.9411x | 0.201877s | 0.216519s | 0.9324x | MATCH / MATCH |
| cancel_math | 0.073466s | 0.074540s | 0.9856x | 0.072873s | 0.073926s | 0.9858x | MATCH / MATCH |
| bit_clear | 0.000399s | 0.000222s | 1.7973x | 0.000458s | 0.000750s | 0.6100x | MATCH / MATCH |
| queue_drain | 0.130644s | 0.101807s | 1.2833x | 0.124779s | 0.100046s | 1.2472x | MATCH / MATCH |
| queue_drain_sym | 0.036715s | 0.072704s | 0.5050x | 0.035471s | 0.070797s | 0.5010x | MATCH / MATCH |
| queue_drain_idio | 0.180540s | 0.073481s | 2.4569x | 0.185146s | 0.070196s | 2.6376x | MATCH / MATCH |
| stack_push_pop | 0.035556s | 0.069651s | 0.5105x | 0.036942s | 0.071376s | 0.5176x | MATCH / MATCH |
| interval_step | 0.074496s | 0.076818s | 0.9698x | 0.074237s | 0.075457s | 0.9838x | MATCH / MATCH |
| telemetry_stream | 0.139421s | 0.209692s | 0.6649x | 0.137162s | 0.205000s | 0.6691x | MATCH / MATCH |
| pid_control | 0.307967s | 0.303289s | 1.0154x | 0.312980s | 0.302015s | 1.0363x | MATCH / MATCH |
| matrix_pipeline | 0.248913s | 0.236356s | 1.0531x | 0.251496s | 0.239432s | 1.0504x | MATCH / MATCH |
| accumulator_flush | 0.131834s | 0.208660s | 0.6318x | 0.124914s | 0.210858s | 0.5924x | MATCH / MATCH |
| sweep_sparse | 0.155986s | 0.157204s | 0.9923x | 0.156204s | 0.158131s | 0.9878x | MATCH / MATCH |
| sweep_mid | 0.160169s | 0.200370s | 0.7994x | 0.160259s | 0.214604s | 0.7468x | MATCH / MATCH |
| sweep_dense | 0.298408s | 0.310636s | 0.9606x | 0.295850s | 0.313994s | 0.9422x | MATCH / MATCH |
| sweep_arr | 0.305487s | 0.311530s | 0.9806x | 0.305771s | 0.313564s | 0.9751x | MATCH / MATCH |
| series_converge | 0.000314s | 0.000216s | 1.4569x | 0.000539s | 0.000611s | 0.8828x | MATCH / MATCH |
| global_lifetime | 0.037289s | 0.092821s | 0.4017x | 0.036444s | 0.091340s | 0.3990x | MATCH / MATCH |
| deep_recursion | 0.000568s | 0.001032s | 0.5504x | 0.000739s | 0.000537s | 1.3765x | MATCH / MATCH |
| arena_churn | 0.052717s | 0.076941s | 0.6852x | 0.048785s | 0.073027s | 0.6680x | MATCH / MATCH |
| linked_list | 1.401708s | 2.713241s | 0.5166x | 1.408625s | 2.721767s | 0.5175x | MATCH / MATCH |
| hash_ops | 1.145140s | 1.060143s | 1.0802x | 1.085563s | 1.027083s | 1.0569x | MATCH / MATCH |
| hash_ops_idio | 2.782188s | 0.913800s | 3.0446x | 2.772028s | 0.922429s | 3.0051x | MATCH / MATCH |
| enemy_swarm | 0.145310s | 0.173667s | 0.8367x | 0.142461s | 0.170244s | 0.8368x | MATCH / MATCH |
| recommender | 0.012916s | 0.012387s | 1.0427x | 0.012864s | 0.011259s | 1.1426x | MATCH / MATCH |
| ws_frame | 0.018236s | 0.014387s | 1.2676x | 0.017162s | 0.015043s | 1.1408x | MATCH / MATCH |
| fsm_dispatch | 0.191893s | 0.252744s | 0.7592x | 0.188929s | 0.253944s | 0.7440x | MATCH / MATCH |
| arena_bump | 0.381788s | 0.063035s | 6.0567x | 0.405800s | 0.059950s | 6.7690x | MATCH / MATCH |
| spsc_ring | 0.276332s | 0.115172s | 2.3993x | 0.272312s | 0.118287s | 2.3021x | MATCH / MATCH |
| bridge_glue | done |  |  | done |  |  | MATCH / MATCH |
| bridge_multi | done |  |  | done |  |  | PASS / PASS |

Of 42 timed rows, 25 favored Briev and 17 favored C.

## Largest observed ratios

- nbody_newton_accel (17.9595×)
- arena_bump (6.7690×)
- hash_ops_idio (3.0051×)
- queue_drain_idio (2.6376×)
- spsc_ring (2.3021×)
- deep_recursion (1.3765×)
- queue_drain (1.2472×)
- nbody_sqrt_idio (1.2132×)
