# Batch 13 runtime comparison

Baseline 38e382e21 and the [Batch 13 source](../../docs/plans/2026-12-22-171500-batch-thirteen.md)
were built in separate clean source trees with `cargo build --locked --release`.
Both used `bash benchmarks/build_and_bench.sh --runtime`. Times are mean
child user CPU seconds over five samples. Ratios divide Briev by C.
All timed cases matched at the harness bounds. These are provisional
measurements on a shared machine. Baseline timing overlapped other builds.
Both trees used cached Koffi 3.5.1 for the untimed bridge. The suite
checks runtime behavior. These shared-host ratios do not isolate the
effect of a compiler change.

| Program | Baseline Briev | C | Ratio | Batch 13 Briev | C | Ratio | Checks |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| ring_buffer | 0.045406s | 0.048929s | 0.9280x | 0.049018s | 0.048963s | 1.0011x | MATCH / MATCH |
| float_math | 0.045871s | 0.075243s | 0.6096x | 0.043383s | 0.072812s | 0.5958x | MATCH / MATCH |
| float_math_nonzero | 0.148351s | 0.161578s | 0.9181x | 0.141832s | 0.162110s | 0.8749x | MATCH / MATCH |
| sparse_dispatch | 0.050921s | 0.050154s | 1.0153x | 0.055585s | 0.050473s | 1.1013x | MATCH / MATCH |
| print_loop | 0.026521s | 0.050070s | 0.5297x | 0.024947s | 0.048794s | 0.5113x | MATCH / MATCH |
| nbody_newton | 4.104820s | 6.230049s | 0.6589x | 4.727992s | 6.781014s | 0.6972x | MATCH / MATCH |
| nbody_newton_accel | 1.548063s | 0.112272s | 13.7885x | 2.143367s | 0.145389s | 14.7423x | MATCH / MATCH |
| nbody_sqrt | 2.304858s | 2.829389s | 0.8146x | 2.294483s | 2.988077s | 0.7679x | MATCH / MATCH |
| nbody_sqrt_idio | 2.164771s | 1.864476s | 1.1611x | 2.510695s | 2.430967s | 1.0328x | MATCH / MATCH |
| fasta | 0.194126s | 0.276737s | 0.7015x | 0.201028s | 0.281700s | 0.7136x | MATCH / MATCH |
| fannkuch_redux | 0.054887s | 0.056914s | 0.9644x | 0.068566s | 0.065302s | 1.0500x | MATCH / MATCH |
| mandelbrot | 0.617674s | 0.567873s | 1.0877x | 0.755593s | 0.678949s | 1.1129x | MATCH / MATCH |
| kalman_filter_runtime | 0.400252s | 0.421184s | 0.9503x | 0.427107s | 0.479629s | 0.8905x | MATCH / MATCH |
| knucleotide | 0.189028s | 0.189701s | 0.9965x | 0.198646s | 0.208861s | 0.9511x | MATCH / MATCH |
| cancel_math | 0.052115s | 0.052728s | 0.9884x | 0.058093s | 0.056073s | 1.0360x | MATCH / MATCH |
| bit_clear | 0.000510s | 0.000261s | 1.9586x | 0.000255s | 0.000261s | 0.9763x | MATCH / MATCH |
| queue_drain | 0.104040s | 0.077131s | 1.3489x | 0.107372s | 0.089147s | 1.2044x | MATCH / MATCH |
| queue_drain_sym | 0.029433s | 0.044352s | 0.6636x | 0.028875s | 0.053223s | 0.5425x | MATCH / MATCH |
| queue_drain_idio | 0.173357s | 0.051121s | 3.3911x | 0.178248s | 0.057209s | 3.1157x | MATCH / MATCH |
| stack_push_pop | 0.020165s | 0.043982s | 0.4585x | 0.029725s | 0.059695s | 0.4980x | MATCH / MATCH |
| interval_step | 0.057431s | 0.054440s | 1.0549x | 0.067177s | 0.064677s | 1.0387x | MATCH / MATCH |
| telemetry_stream | 0.137076s | 0.144624s | 0.9478x | 0.134027s | 0.194477s | 0.6892x | MATCH / MATCH |
| pid_control | 0.306517s | 0.300967s | 1.0184x | 0.309774s | 0.302840s | 1.0229x | MATCH / MATCH |
| matrix_pipeline | 0.246942s | 0.233103s | 1.0594x | 0.247240s | 0.235619s | 1.0493x | MATCH / MATCH |
| accumulator_flush | 0.095320s | 0.121197s | 0.7865x | 0.094269s | 0.151894s | 0.6206x | MATCH / MATCH |
| sweep_sparse | 0.156199s | 0.152033s | 1.0274x | 0.156051s | 0.159775s | 0.9767x | MATCH / MATCH |
| sweep_mid | 0.142340s | 0.167730s | 0.8486x | 0.154266s | 0.198407s | 0.7775x | MATCH / MATCH |
| sweep_dense | 0.303522s | 0.315075s | 0.9633x | 0.297247s | 0.311934s | 0.9529x | MATCH / MATCH |
| sweep_arr | 0.303112s | 0.315930s | 0.9594x | 0.304067s | 0.310440s | 0.9795x | MATCH / MATCH |
| series_converge | 0.000507s | 0.000496s | 1.0205x | 0.000000s | 0.000158s | 0.0000x | MATCH / MATCH |
| global_lifetime | 0.022383s | 0.059506s | 0.3761x | 0.028437s | 0.071186s | 0.3995x | MATCH / MATCH |
| deep_recursion | 0.000230s | 0.000233s | 0.9888x | 0.000110s | 0.000110s | 0.9946x | MATCH / MATCH |
| arena_churn | 0.034653s | 0.050222s | 0.6900x | 0.046010s | 0.067756s | 0.6791x | MATCH / MATCH |
| linked_list | 0.951221s | 2.032153s | 0.4681x | 1.382195s | 2.576010s | 0.5366x | MATCH / MATCH |
| hash_ops | 1.302720s | 1.309976s | 0.9945x | 1.079411s | 1.010862s | 1.0678x | MATCH / MATCH |
| hash_ops_idio | 2.916654s | 1.002366s | 2.9098x | 2.841853s | 0.924741s | 3.0731x | MATCH / MATCH |
| enemy_swarm | 0.136330s | 0.170497s | 0.7996x | 0.151610s | 0.175415s | 0.8643x | MATCH / MATCH |
| recommender | 0.013758s | 0.012488s | 1.1017x | 0.012060s | 0.012112s | 0.9957x | MATCH / MATCH |
| ws_frame | 0.017755s | 0.015221s | 1.1664x | 0.017466s | 0.014461s | 1.2078x | MATCH / MATCH |
| fsm_dispatch | 0.183251s | 0.246145s | 0.7445x | 0.192218s | 0.255391s | 0.7526x | MATCH / MATCH |
| arena_bump | 0.392348s | 0.062765s | 6.2510x | 0.410153s | 0.061147s | 6.7076x | MATCH / MATCH |
| spsc_ring | 0.274528s | 0.115713s | 2.3725x | 0.276357s | 0.122640s | 2.2534x | MATCH / MATCH |
| bridge_glue | done |  |  | done |  |  | MATCH / MATCH |
| bridge_multi | done |  |  | done |  |  | PASS / PASS |

Of 42 timed rows, 25 favored Briev and 17 favored C.

## Largest observed ratios

- nbody_newton_accel (14.7423×)
- arena_bump (6.7076×)
- queue_drain_idio (3.1157×)
- hash_ops_idio (3.0731×)
- spsc_ring (2.2534×)
- ws_frame (1.2078×)
- queue_drain (1.2044×)
- mandelbrot (1.1129×)
