# Batch 15 runtime comparison

Baseline 744d3a307 and the [Batch 15 source](../../docs/plans/2026-12-22-203100-batch-fifteen.md)
were built in separate clean source trees with `cargo build --locked --release`.
Both used `bash benchmarks/build_and_bench.sh --runtime`. Times are mean
child user CPU seconds over five samples. Ratios divide Briev by C.
All timed cases matched at the harness bounds. These are provisional
measurements on a shared machine. Both trees used cached Koffi 3.5.1 for
the untimed bridge. The suite checks runtime behavior. These shared-host
ratios do not isolate the effect of a compiler change.

| Program | Baseline Briev | C | Ratio | Batch 15 Briev | C | Ratio | Checks |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| ring_buffer | 0.052205s | 0.057573s | 0.9068x | 0.043321s | 0.042964s | 1.0083x | MATCH / MATCH |
| float_math | 0.044629s | 0.077068s | 0.5791x | 0.044209s | 0.072656s | 0.6085x | MATCH / MATCH |
| float_math_nonzero | 0.145308s | 0.163240s | 0.8902x | 0.144168s | 0.154323s | 0.9342x | MATCH / MATCH |
| sparse_dispatch | 0.067965s | 0.064203s | 1.0586x | 0.045840s | 0.041016s | 1.1176x | MATCH / MATCH |
| print_loop | 0.032866s | 0.071213s | 0.4615x | 0.026639s | 0.051517s | 0.5171x | MATCH / MATCH |
| nbody_newton | 4.444632s | 6.202823s | 0.7165x | 4.033138s | 6.190524s | 0.6515x | MATCH / MATCH |
| nbody_newton_accel | 1.275415s | 0.096455s | 13.2230x | 1.300916s | 0.098756s | 13.1731x | MATCH / MATCH |
| nbody_sqrt | 2.035031s | 2.764984s | 0.7360x | 2.125897s | 2.763325s | 0.7693x | MATCH / MATCH |
| nbody_sqrt_idio | 2.288974s | 1.832605s | 1.2490x | 2.179197s | 1.775256s | 1.2275x | MATCH / MATCH |
| fasta | 0.196253s | 0.261239s | 0.7512x | 0.192135s | 0.255332s | 0.7525x | MATCH / MATCH |
| fannkuch_redux | 0.048211s | 0.046685s | 1.0327x | 0.055191s | 0.048114s | 1.1471x | MATCH / MATCH |
| mandelbrot | 0.616815s | 0.580461s | 1.0626x | 0.628435s | 0.593936s | 1.0581x | MATCH / MATCH |
| kalman_filter_runtime | 0.398624s | 0.429738s | 0.9276x | 0.411235s | 0.431580s | 0.9529x | MATCH / MATCH |
| knucleotide | 0.181691s | 0.177783s | 1.0220x | 0.181760s | 0.180894s | 1.0048x | MATCH / MATCH |
| cancel_math | 0.047914s | 0.051955s | 0.9222x | 0.050999s | 0.049267s | 1.0352x | MATCH / MATCH |
| bit_clear | 0.000199s | 0.000419s | 0.4754x | 0.000100s | 0.000102s | 0.9785x | MATCH / MATCH |
| queue_drain | 0.070998s | 0.060946s | 1.1649x | 0.079777s | 0.064276s | 1.2412x | MATCH / MATCH |
| queue_drain_sym | 0.025563s | 0.043398s | 0.5890x | 0.025088s | 0.041370s | 0.6064x | MATCH / MATCH |
| queue_drain_idio | 0.172997s | 0.043668s | 3.9617x | 0.174299s | 0.042673s | 4.0846x | MATCH / MATCH |
| stack_push_pop | 0.018623s | 0.043418s | 0.4289x | 0.023069s | 0.042209s | 0.5466x | MATCH / MATCH |
| interval_step | 0.049923s | 0.062707s | 0.7961x | 0.055642s | 0.050553s | 1.1007x | MATCH / MATCH |
| telemetry_stream | 0.132265s | 0.141557s | 0.9344x | 0.131843s | 0.141095s | 0.9344x | MATCH / MATCH |
| pid_control | 0.299823s | 0.289382s | 1.0361x | 0.308271s | 0.298159s | 1.0339x | MATCH / MATCH |
| matrix_pipeline | 0.242316s | 0.228697s | 1.0596x | 0.245459s | 0.231119s | 1.0620x | MATCH / MATCH |
| accumulator_flush | 0.076092s | 0.119508s | 0.6367x | 0.076935s | 0.118876s | 0.6472x | MATCH / MATCH |
| sweep_sparse | 0.153900s | 0.146396s | 1.0513x | 0.152551s | 0.143854s | 1.0605x | MATCH / MATCH |
| sweep_mid | 0.142648s | 0.148137s | 0.9629x | 0.138527s | 0.144267s | 0.9602x | MATCH / MATCH |
| sweep_dense | 0.301078s | 0.316614s | 0.9509x | 0.301448s | 0.318974s | 0.9451x | MATCH / MATCH |
| sweep_arr | 0.302643s | 0.318715s | 0.9496x | 0.303834s | 0.314210s | 0.9670x | MATCH / MATCH |
| series_converge | 0.000340s | 0.000412s | 0.8249x | 0.000403s | 0.000420s | 0.9596x | MATCH / MATCH |
| global_lifetime | 0.021545s | 0.052618s | 0.4095x | 0.021751s | 0.052206s | 0.4166x | MATCH / MATCH |
| deep_recursion | 0.000490s | 0.000311s | 1.5753x | 0.000000s | 0.000200s | 0.0000x | MATCH / MATCH |
| arena_churn | 0.031080s | 0.049392s | 0.6292x | 0.030144s | 0.050641s | 0.5952x | MATCH / MATCH |
| linked_list | 0.875307s | 1.686933s | 0.5189x | 0.855396s | 1.651100s | 0.5181x | MATCH / MATCH |
| hash_ops | 0.687523s | 0.674736s | 1.0190x | 0.692100s | 0.680609s | 1.0169x | MATCH / MATCH |
| hash_ops_idio | 1.799302s | 0.644794s | 2.7905x | 1.785976s | 0.631745s | 2.8271x | MATCH / MATCH |
| enemy_swarm | 0.089790s | 0.106733s | 0.8413x | 0.088289s | 0.103772s | 0.8508x | MATCH / MATCH |
| recommender | 0.010737s | 0.011310s | 0.9494x | 0.010964s | 0.011101s | 0.9877x | MATCH / MATCH |
| ws_frame | 0.012384s | 0.011068s | 1.1189x | 0.012234s | 0.010128s | 1.2079x | MATCH / MATCH |
| fsm_dispatch | 0.150763s | 0.156178s | 0.9653x | 0.133892s | 0.144980s | 0.9235x | MATCH / MATCH |
| arena_bump | 0.365417s | 0.056151s | 6.5077x | 0.357021s | 0.045640s | 7.8226x | MATCH / MATCH |
| spsc_ring | 0.171157s | 0.078720s | 2.1742x | 0.169017s | 0.071833s | 2.3529x | MATCH / MATCH |
| bridge_glue | done |  |  | done |  |  | MATCH / MATCH |
| bridge_multi | done |  |  | done |  |  | PASS / PASS |

Of 42 timed rows, 23 favored Briev and 19 favored C.

## Largest observed ratios

- nbody_newton_accel (13.1731×)
- arena_bump (7.8226×)
- queue_drain_idio (4.0846×)
- hash_ops_idio (2.8271×)
- spsc_ring (2.3529×)
- queue_drain (1.2412×)
- nbody_sqrt_idio (1.2275×)
- ws_frame (1.2079×)
