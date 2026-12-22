# HIR analysis selection and runtime checks

[Batch eight](../../docs/plans/2026-12-22-075530-hir-authority-eight.md) compares
parent `9d79ba8fb` with the candidate using separate clean release builds
and `bash benchmarks/build_and_bench.sh --runtime`. Ratios divide Briev
seconds by C seconds. Both runs matched their C outputs in all 42 timed
cases. The candidate overlapped workspace testing. These single runs are
provisional and cannot establish a speedup or a regression.

| Program | Parent Briev | Parent C | Ratio | Candidate Briev | Candidate C | Ratio | Both checks |
|---|---:|---:|---:|---:|---:|---:|---|
| ring_buffer | 0.047216s | 0.045467s | 1.0385x | 0.075756s | 0.070087s | 1.0809x | MATCH |
| float_math | 0.043396s | 0.076298s | 0.5688x | 0.043019s | 0.077433s | 0.5556x | MATCH |
| float_math_nonzero | 0.140941s | 0.158715s | 0.8880x | 0.142189s | 0.161962s | 0.8779x | MATCH |
| sparse_dispatch | 0.049366s | 0.044927s | 1.0988x | 0.068409s | 0.051592s | 1.3259x | MATCH |
| print_loop | 0.031298s | 0.048552s | 0.6446x | 0.037121s | 0.076845s | 0.4831x | MATCH |
| nbody_newton | 4.042436s | 6.083577s | 0.6645x | 4.595200s | 6.631424s | 0.6929x | MATCH |
| nbody_newton_accel | 1.179213s | 0.090130s | 13.0835x | 1.632196s | 0.102456s | 15.9307x | MATCH |
| nbody_sqrt | 2.005503s | 2.750201s | 0.7292x | 2.407911s | 3.106052s | 0.7752x | MATCH |
| nbody_sqrt_idio | 2.130476s | 1.766636s | 1.2060x | 2.480113s | 2.440904s | 1.0161x | MATCH |
| fasta | 0.198401s | 0.255064s | 0.7778x | 0.199524s | 0.306085s | 0.6519x | MATCH |
| fannkuch_redux | 0.049297s | 0.049867s | 0.9886x | 0.080691s | 0.077268s | 1.0443x | MATCH |
| mandelbrot | 0.621433s | 0.567172s | 1.0957x | 0.787444s | 0.725712s | 1.0851x | MATCH |
| kalman_filter_runtime | 0.399037s | 0.419472s | 0.9513x | 0.456029s | 0.516123s | 0.8836x | MATCH |
| knucleotide | 0.192913s | 0.184290s | 1.0468x | 0.200786s | 0.218468s | 0.9191x | MATCH |
| cancel_math | 0.053573s | 0.053554s | 1.0004x | 0.075115s | 0.073817s | 1.0176x | MATCH |
| bit_clear | 0.000363s | 0.000342s | 1.0608x | 0.000413s | 0.000766s | 0.5395x | MATCH |
| queue_drain | 0.031005s | 0.045210s | 0.6858x | 0.036781s | 0.070753s | 0.5198x | MATCH |
| queue_drain_sym | 0.026812s | 0.045444s | 0.5900x | 0.035040s | 0.072946s | 0.4804x | MATCH |
| queue_drain_idio | 0.176016s | 0.044066s | 3.9944x | 0.184523s | 0.071891s | 2.5667x | MATCH |
| stack_push_pop | 0.019448s | 0.042981s | 0.4525x | 0.037867s | 0.071974s | 0.5261x | MATCH |
| interval_step | 0.050706s | 0.054145s | 0.9365x | 0.073134s | 0.074842s | 0.9772x | MATCH |
| telemetry_stream | 0.132881s | 0.143217s | 0.9278x | 0.137160s | 0.209053s | 0.6561x | MATCH |
| pid_control | 0.313281s | 0.315840s | 0.9919x | 0.314388s | 0.305140s | 1.0303x | MATCH |
| matrix_pipeline | 0.249021s | 0.233861s | 1.0648x | 0.251756s | 0.238733s | 1.0546x | MATCH |
| accumulator_flush | 0.079932s | 0.118090s | 0.6769x | 0.130623s | 0.207850s | 0.6284x | MATCH |
| sweep_sparse | 0.155537s | 0.149489s | 1.0405x | 0.156292s | 0.157499s | 0.9923x | MATCH |
| sweep_mid | 0.142341s | 0.145331s | 0.9794x | 0.159690s | 0.212404s | 0.7518x | MATCH |
| sweep_dense | 0.305987s | 0.317233s | 0.9645x | 0.295995s | 0.312093s | 0.9484x | MATCH |
| sweep_arr | 0.303641s | 0.317699s | 0.9558x | 0.304714s | 0.311422s | 0.9785x | MATCH |
| series_converge | 0.000341s | 0.000248s | 1.3723x | 0.000518s | 0.000598s | 0.8662x | MATCH |
| global_lifetime | 0.022918s | 0.053571s | 0.4278x | 0.037534s | 0.094523s | 0.3971x | MATCH |
| deep_recursion | 0.000333s | 0.000512s | 0.6508x | 0.000938s | 0.000205s | 4.5731x | MATCH |
| arena_churn | 0.033607s | 0.066849s | 0.5027x | 0.051270s | 0.091117s | 0.5627x | MATCH |
| linked_list | 0.847021s | 1.584076s | 0.5347x | 1.390995s | 2.703258s | 0.5146x | MATCH |
| hash_ops | 0.727009s | 0.655596s | 1.1089x | 1.018397s | 1.001466s | 1.0169x | MATCH |
| hash_ops_idio | 1.900239s | 0.712335s | 2.6676x | 2.828302s | 0.940892s | 3.0060x | MATCH |
| enemy_swarm | 0.090398s | 0.108454s | 0.8335x | 0.149571s | 0.167392s | 0.8935x | MATCH |
| recommender | 0.011448s | 0.010297s | 1.1118x | 0.011615s | 0.010915s | 1.0642x | MATCH |
| ws_frame | 0.013781s | 0.010620s | 1.2977x | 0.012369s | 0.010621s | 1.1646x | MATCH |
| fsm_dispatch | 0.141188s | 0.150227s | 0.9398x | 0.168411s | 0.207491s | 0.8117x | MATCH |
| arena_bump | 0.354355s | 0.048622s | 7.2880x | 0.401872s | 0.061155s | 6.5714x | MATCH |
| spsc_ring | 0.166870s | 0.071778s | 2.3248x | 0.218867s | 0.099860s | 2.1917x | MATCH |
