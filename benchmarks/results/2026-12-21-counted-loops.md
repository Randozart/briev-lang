# Counted loop correctness and runtime comparison

Parent `b913d4f37` and the batch six candidate used separate clean release
builds and `bash benchmarks/build_and_bench.sh --runtime`. Times are
seconds. Ratios divide Briev time by C time. Each column pair comes from
one suite run. The runs establish output parity and identify cases for
repeat measurements. They cannot establish a speedup or a regression.

| Program | Parent Briev | Parent C | Ratio | Candidate Briev | Candidate C | Ratio | Both checks |
|---|---:|---:|---:|---:|---:|---:|---|
| ring_buffer | 0.049772s | 0.049079s | 1.0141x | 0.043052s | 0.047690s | 0.9027x | MATCH |
| float_math | 0.043731s | 0.072010s | 0.6073x | 0.047261s | 0.071849s | 0.6578x | MATCH |
| float_math_nonzero | 0.144796s | 0.161931s | 0.8942x | 0.142802s | 0.157600s | 0.9061x | MATCH |
| sparse_dispatch | 0.046193s | 0.042546s | 1.0857x | 0.047613s | 0.044800s | 1.0628x | MATCH |
| print_loop | 0.026064s | 0.046321s | 0.5627x | 0.024993s | 0.048590s | 0.5144x | MATCH |
| nbody_newton | 4.140510s | 6.226677s | 0.6650x | 4.012340s | 6.111209s | 0.6566x | MATCH |
| nbody_newton_accel | 1.235378s | 0.092582s | 13.3436x | 1.207201s | 0.086587s | 13.9420x | MATCH |
| nbody_sqrt | 2.047579s | 2.815973s | 0.7271x | 2.028580s | 2.755803s | 0.7361x | MATCH |
| nbody_sqrt_idio | 2.202992s | 1.849738s | 1.1910x | 2.124518s | 1.796789s | 1.1824x | MATCH |
| fasta | 0.195613s | 0.260077s | 0.7521x | 0.195922s | 0.265633s | 0.7376x | MATCH |
| fannkuch_redux | 0.050544s | 0.045038s | 1.1222x | 0.048376s | 0.048082s | 1.0061x | MATCH |
| mandelbrot | 0.647304s | 0.613134s | 1.0557x | 0.628680s | 0.569117s | 1.1047x | MATCH |
| kalman_filter_runtime | 0.416430s | 0.442804s | 0.9404x | 0.398028s | 0.432451s | 0.9204x | MATCH |
| knucleotide | 0.189599s | 0.189563s | 1.0002x | 0.185840s | 0.187538s | 0.9909x | MATCH |
| cancel_math | 0.052892s | 0.054095s | 0.9778x | 0.047059s | 0.052601s | 0.8946x | MATCH |
| bit_clear | 0.000504s | 0.000385s | 1.3067x | 0.000262s | 0.000237s | 1.1081x | MATCH |
| queue_drain | 0.026251s | 0.044884s | 0.5849x | 0.025710s | 0.044616s | 0.5762x | MATCH |
| queue_drain_sym | 0.029420s | 0.044533s | 0.6606x | 0.026109s | 0.043211s | 0.6042x | MATCH |
| queue_drain_idio | 0.178628s | 0.043925s | 4.0666x | 0.176715s | 0.043935s | 4.0222x | MATCH |
| stack_push_pop | 0.021626s | 0.045635s | 0.4739x | 0.019246s | 0.043815s | 0.4393x | MATCH |
| interval_step | 0.056358s | 0.058814s | 0.9582x | 0.054748s | 0.052608s | 1.0407x | MATCH |
| telemetry_stream | 0.134023s | 0.149432s | 0.8969x | 0.132587s | 0.152940s | 0.8669x | MATCH |
| pid_control | 0.312486s | 0.307366s | 1.0167x | 0.313045s | 0.308309s | 1.0154x | MATCH |
| matrix_pipeline | 0.248135s | 0.230993s | 1.0742x | 0.247279s | 0.235195s | 1.0514x | MATCH |
| accumulator_flush | 0.077387s | 0.128483s | 0.6023x | 0.080104s | 0.127487s | 0.6283x | MATCH |
| sweep_sparse | 0.154631s | 0.151393s | 1.0214x | 0.154349s | 0.149403s | 1.0331x | MATCH |
| sweep_mid | 0.141366s | 0.148608s | 0.9513x | 0.143306s | 0.148337s | 0.9661x | MATCH |
| sweep_dense | 0.303646s | 0.315190s | 0.9634x | 0.304304s | 0.321688s | 0.9460x | MATCH |
| sweep_arr | 0.310527s | 0.319746s | 0.9712x | 0.305511s | 0.318610s | 0.9589x | MATCH |
| series_converge | 0.000358s | 0.000352s | 1.0182x | 0.000116s | 0.000118s | 0.9797x | MATCH |
| global_lifetime | 0.025386s | 0.055298s | 0.4591x | 0.022051s | 0.054017s | 0.4082x | MATCH |
| deep_recursion | 0.000471s | 0.000130s | 3.6150x | 0.000330s | 0.000379s | 0.8698x | MATCH |
| arena_churn | 0.031304s | 0.073792s | 0.4242x | 0.032610s | 0.076550s | 0.4260x | MATCH |
| linked_list | 0.851202s | 1.586081s | 0.5367x | 0.978557s | 1.793188s | 0.5457x | MATCH |
| hash_ops | 0.721700s | 0.671460s | 1.0748x | 0.762757s | 0.756624s | 1.0081x | MATCH |
| hash_ops_idio | 1.960496s | 0.700930s | 2.7970x | 2.070920s | 0.725841s | 2.8531x | MATCH |
| enemy_swarm | 0.089381s | 0.107738s | 0.8296x | 0.098193s | 0.114692s | 0.8561x | MATCH |
| recommender | 0.011638s | 0.010952s | 1.0627x | 0.011680s | 0.010591s | 1.1028x | MATCH |
| ws_frame | 0.011925s | 0.010954s | 1.0886x | 0.012600s | 0.013143s | 0.9587x | MATCH |
| fsm_dispatch | 0.139199s | 0.148219s | 0.9391x | 0.160701s | 0.190273s | 0.8446x | MATCH |
| arena_bump | 0.354731s | 0.046138s | 7.6885x | 0.360713s | 0.047256s | 7.6331x | MATCH |
| spsc_ring | 0.180846s | 0.073708s | 2.4535x | 0.166359s | 0.071269s | 2.3342x | MATCH |

Both bridge checks passed in each run. For the separate destructive queue
probe, both release HIR settings passed LLVM verification and equaled the
C checksum for seed 7 at bounds 1, 11, 5,000,001 and 50,000,000. The final
checksum was 1,250,000,325,000,000. The two C hash table capacity variants
and the idiomatic Briev program agreed at the last two bounds. Capacity
and occupancy layout still differ in the published comparison. No benchmark
implementation or compiler strategy was changed to compensate.
