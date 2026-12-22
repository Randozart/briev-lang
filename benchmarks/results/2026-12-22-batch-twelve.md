# Batch 12 runtime comparison

Baseline cbc0c446d and the [Batch 12 source](../../docs/plans/2026-12-22-153000-batch-twelve-hir-throughput.md)
were built in separate clean source trees with `cargo build --locked --release`.
Both used `bash benchmarks/build_and_bench.sh --runtime`. Times are mean
child user CPU seconds over five samples. Ratios divide Briev by C.
All timed cases matched at the harness bounds. These are provisional
measurements on a shared machine. Baseline timing overlapped other builds.
The baseline multi-language bridge lacked Koffi on its first run and
passed a separate rerun with cached Koffi 3.5.1. The bridges are untimed.

Queue and arena changed workloads. The old queue read without popping
and the old arena reference kept every iteration live. Exclude both
rows from historical speed comparisons. Other rows need controlled A/B
before attributing any difference to the compiler.

| Program | Baseline Briev | C | Ratio | Batch 12 Briev | C | Ratio | Checks |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| ring_buffer | 0.042259s | 0.044265s | 0.9547x | 0.043086s | 0.044527s | 0.9677x | MATCH / MATCH |
| float_math | 0.042661s | 0.071786s | 0.5943x | 0.043021s | 0.071828s | 0.5989x | MATCH / MATCH |
| float_math_nonzero | 0.144477s | 0.160686s | 0.8991x | 0.142027s | 0.156839s | 0.9056x | MATCH / MATCH |
| sparse_dispatch | 0.067844s | 0.056012s | 1.2112x | 0.045294s | 0.043460s | 1.0422x | MATCH / MATCH |
| print_loop | 0.028921s | 0.044808s | 0.6455x | 0.026975s | 0.045805s | 0.5889x | MATCH / MATCH |
| nbody_newton | 4.085891s | 6.222480s | 0.6566x | 4.055653s | 6.122934s | 0.6624x | MATCH / MATCH |
| nbody_newton_accel | 1.315306s | 0.090771s | 14.4904x | 1.254827s | 0.090210s | 13.9101x | MATCH / MATCH |
| nbody_sqrt | 2.375865s | 2.946473s | 0.8063x | 2.008135s | 2.838769s | 0.7074x | MATCH / MATCH |
| nbody_sqrt_idio | 2.354716s | 1.867145s | 1.2611x | 2.086216s | 1.729510s | 1.2062x | MATCH / MATCH |
| fasta | 0.195822s | 0.258841s | 0.7565x | 0.198841s | 0.252090s | 0.7888x | MATCH / MATCH |
| fannkuch_redux | 0.048437s | 0.047013s | 1.0303x | 0.050115s | 0.047720s | 1.0502x | MATCH / MATCH |
| mandelbrot | 0.620005s | 0.571305s | 1.0852x | 0.607037s | 0.564714s | 1.0749x | MATCH / MATCH |
| kalman_filter_runtime | 0.404384s | 0.420701s | 0.9612x | 0.406126s | 0.416104s | 0.9760x | MATCH / MATCH |
| knucleotide | 0.188044s | 0.184470s | 1.0194x | 0.177596s | 0.183279s | 0.9690x | MATCH / MATCH |
| cancel_math | 0.049037s | 0.052269s | 0.9382x | 0.047887s | 0.051192s | 0.9354x | MATCH / MATCH |
| bit_clear | 0.000592s | 0.000110s | 5.3641x | 0.000250s | 0.000117s | 2.1312x | MATCH / MATCH |
| queue_drain | 0.027484s | 0.043535s | 0.6313x | 0.077491s | 0.061992s | 1.2500x | MATCH / MATCH |
| queue_drain_sym | 0.026832s | 0.043712s | 0.6138x | 0.029282s | 0.046658s | 0.6276x | MATCH / MATCH |
| queue_drain_idio | 0.174776s | 0.042092s | 4.1522x | 0.177699s | 0.046713s | 3.8041x | MATCH / MATCH |
| stack_push_pop | 0.019474s | 0.045026s | 0.4325x | 0.021087s | 0.045536s | 0.4631x | MATCH / MATCH |
| interval_step | 0.052830s | 0.050443s | 1.0473x | 0.050681s | 0.051332s | 0.9873x | MATCH / MATCH |
| telemetry_stream | 0.131967s | 0.138010s | 0.9562x | 0.132805s | 0.143711s | 0.9241x | MATCH / MATCH |
| pid_control | 0.307692s | 0.307529s | 1.0005x | 0.314060s | 0.300577s | 1.0449x | MATCH / MATCH |
| matrix_pipeline | 0.244590s | 0.231488s | 1.0566x | 0.246786s | 0.232141s | 1.0631x | MATCH / MATCH |
| accumulator_flush | 0.075827s | 0.120914s | 0.6271x | 0.079316s | 0.122589s | 0.6470x | MATCH / MATCH |
| sweep_sparse | 0.156016s | 0.146879s | 1.0622x | 0.155145s | 0.146174s | 1.0614x | MATCH / MATCH |
| sweep_mid | 0.140567s | 0.149449s | 0.9406x | 0.144159s | 0.148734s | 0.9692x | MATCH / MATCH |
| sweep_dense | 0.308093s | 0.315465s | 0.9766x | 0.304247s | 0.324404s | 0.9379x | MATCH / MATCH |
| sweep_arr | 0.303101s | 0.315848s | 0.9596x | 0.307516s | 0.318139s | 0.9666x | MATCH / MATCH |
| series_converge | 0.000450s | 0.000458s | 0.9821x | 0.000349s | 0.000440s | 0.7937x | MATCH / MATCH |
| global_lifetime | 0.021042s | 0.052917s | 0.3976x | 0.023769s | 0.055105s | 0.4313x | MATCH / MATCH |
| deep_recursion | 0.000337s | 0.000236s | 1.4297x | 0.000386s | 0.000370s | 1.0449x | MATCH / MATCH |
| arena_churn | 0.030309s | 0.085504s | 0.3545x | 0.032645s | 0.053774s | 0.6071x | MATCH / MATCH |
| linked_list | 1.022420s | 2.091842s | 0.4888x | 0.792911s | 1.537807s | 0.5156x | MATCH / MATCH |
| hash_ops | 0.955740s | 0.909906s | 1.0504x | 0.674694s | 0.667930s | 1.0101x | MATCH / MATCH |
| hash_ops_idio | 2.237350s | 0.749786s | 2.9840x | 1.928159s | 0.713432s | 2.7027x | MATCH / MATCH |
| enemy_swarm | 0.132857s | 0.136955s | 0.9701x | 0.096508s | 0.114340s | 0.8440x | MATCH / MATCH |
| recommender | 0.011423s | 0.012028s | 0.9497x | 0.011312s | 0.011443s | 0.9886x | MATCH / MATCH |
| ws_frame | 0.015653s | 0.013583s | 1.1525x | 0.012209s | 0.010110s | 1.2075x | MATCH / MATCH |
| fsm_dispatch | 0.165672s | 0.188232s | 0.8801x | 0.138982s | 0.153909s | 0.9030x | MATCH / MATCH |
| arena_bump | 0.368705s | 0.053740s | 6.8609x | 0.358567s | 0.048637s | 7.3723x | MATCH / MATCH |
| spsc_ring | 0.215587s | 0.077809s | 2.7707x | 0.169180s | 0.076494s | 2.2117x | MATCH / MATCH |
| bridge_glue | done |  |  | done |  |  | MATCH / MATCH |
| bridge_multi | done |  |  | done |  |  | PASS on retry / PASS |

Of 42 timed rows, 25 favored Briev and 17 favored C.

## Largest observed ratios

- nbody_newton_accel (13.9101×)
- arena_bump (7.3723×)
- queue_drain_idio (3.8041×)
- hash_ops_idio (2.7027×)
- spsc_ring (2.2117×)
- bit_clear (2.1312×)
- queue_drain (1.2500×)
- ws_frame (1.2075×)

## Experiments to run next

- The linked baseline C body update includes packed `vdivps`. Briev
  shows scalar `vdivss` and its IR includes both an accelerator probe
  and a CPU implementation. Trace which path runs, then compare loop
  vectorization with equal floating-point settings and dispatch costs
  isolated. The instruction listing alone cannot explain the ratio.
- For `arena_bump`, Briev IR calls the allocator and reset helpers,
  while the linked binary has already inlined those calls. Test whether
  cursor and capacity can stay in registers across the loop. Compare
  linked code and output over multiple resets.
- The list in `queue_drain_idio` discards values and uses a counter
  reference. Check whether private collection work survives before
  comparing it to the seeded FIFO. The corrected FIFO trails C by 25%.
- Increase the work per sample for `bit_clear` before drawing conclusions
  from sub-millisecond user CPU times.
