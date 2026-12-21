# Checked lowering runtime comparison

On 21 December 2026 we built parent `7fe25e60d` and the
[Batch 3 candidate](../../docs/plans/2026-12-21-171829-batch-three-checked-lowering.md) separately in fresh
checkouts with `cargo build --release`. The candidate used the reviewed
source changes on that parent. Its compiler SHA-256 was
`5b07b10154464adb81de937fe08733f55d3add20ee0efe6a86f1645734dc9a65`
before and after timing. Both used cached koffi 3.5.1 for the Node bridge.

Each complete `bash benchmarks/build_and_bench.sh --runtime` run took five
paired samples, reporting mean child user CPU seconds. C used
`-O3 -march=native -ffp-contract=off`. The harness checked output at 5 and
50,000,000, with 50,000 and BODYCOUNT 2,048 for the accelerator timing.
Ratios divide Briev time by C time. The first candidate invocation exited
during bit_clear without a verdict. Direct runs both printed 0 and exited
successfully. The table uses only the subsequent complete run.

Briev had the lower mean in 27 of 42 parent comparisons and 25 of 42
candidate comparisons. Every timed output matched. All 42 emitted LLVM
modules matched byte for byte between builds. Of the linked binaries only
nbody_newton_accel differed. Its text sections differ and the embedded
runtime source paths identify different checkouts. The cause of the text
difference is unconfirmed.

| Program | Parent Briev | Parent C | Ratio | Candidate Briev | Candidate C | Ratio | Both checks |
|---|---:|---:|---:|---:|---:|---:|---|
| ring_buffer | 0.048898s | 0.049127s | 0.9953x | 0.046526s | 0.047666s | 0.9761x | MATCH |
| float_math | 0.046830s | 0.076431s | 0.6127x | 0.046406s | 0.074273s | 0.6248x | MATCH |
| float_math_nonzero | 0.146007s | 0.160913s | 0.9074x | 0.149404s | 0.158211s | 0.9443x | MATCH |
| sparse_dispatch | 0.046665s | 0.046548s | 1.0025x | 0.051602s | 0.046526s | 1.1091x | MATCH |
| print_loop | 0.025960s | 0.046382s | 0.5597x | 0.027074s | 0.049823s | 0.5434x | MATCH |
| nbody_newton | 3.984148s | 6.053325s | 0.6582x | 4.161269s | 6.187390s | 0.6725x | MATCH |
| nbody_newton_accel | 1.201891s | 0.099338s | 12.0990x | 1.156528s | 0.098868s | 11.6977x | MATCH |
| nbody_sqrt | 2.005402s | 2.740532s | 0.7318x | 2.001990s | 2.740525s | 0.7305x | MATCH |
| nbody_sqrt_idio | 2.087938s | 1.729865s | 1.2070x | 2.113827s | 1.727159s | 1.2239x | MATCH |
| fasta | 0.193963s | 0.256204s | 0.7571x | 0.198039s | 0.262238s | 0.7552x | MATCH |
| fannkuch_redux | 0.050223s | 0.052395s | 0.9586x | 0.050821s | 0.048004s | 1.0587x | MATCH |
| mandelbrot | 0.614569s | 0.576711s | 1.0656x | 0.612630s | 0.565142s | 1.0840x | MATCH |
| kalman_filter_runtime | 0.401469s | 0.424414s | 0.9459x | 0.403048s | 0.423485s | 0.9517x | MATCH |
| knucleotide | 0.185480s | 0.184887s | 1.0032x | 0.186817s | 0.185216s | 1.0086x | MATCH |
| cancel_math | 0.050290s | 0.055862s | 0.9003x | 0.048093s | 0.055678s | 0.8638x | MATCH |
| bit_clear | 0.000281s | 0.000247s | 1.1411x | 0.000282s | 0.000248s | 1.1346x | MATCH |
| queue_drain | 0.028588s | 0.045055s | 0.6345x | 0.027138s | 0.043391s | 0.6254x | MATCH |
| queue_drain_sym | 0.026649s | 0.044114s | 0.6041x | 0.027738s | 0.044419s | 0.6245x | MATCH |
| queue_drain_idio | 0.177695s | 0.043281s | 4.1057x | 0.178441s | 0.045099s | 3.9566x | MATCH |
| stack_push_pop | 0.019592s | 0.047684s | 0.4109x | 0.020882s | 0.043791s | 0.4769x | MATCH |
| interval_step | 0.052873s | 0.053269s | 0.9926x | 0.049816s | 0.053355s | 0.9337x | MATCH |
| telemetry_stream | 0.133248s | 0.140011s | 0.9517x | 0.136652s | 0.141711s | 0.9643x | MATCH |
| pid_control | 0.308059s | 0.307858s | 1.0007x | 0.306705s | 0.293677s | 1.0444x | MATCH |
| matrix_pipeline | 0.248042s | 0.232995s | 1.0646x | 0.247621s | 0.233582s | 1.0601x | MATCH |
| accumulator_flush | 0.079897s | 0.122082s | 0.6545x | 0.081538s | 0.126608s | 0.6440x | MATCH |
| sweep_sparse | 0.155538s | 0.147286s | 1.0560x | 0.156559s | 0.144316s | 1.0848x | MATCH |
| sweep_mid | 0.141554s | 0.145697s | 0.9716x | 0.141259s | 0.145720s | 0.9694x | MATCH |
| sweep_dense | 0.305053s | 0.321152s | 0.9499x | 0.307985s | 0.318317s | 0.9675x | MATCH |
| sweep_arr | 0.307736s | 0.324954s | 0.9470x | 0.303312s | 0.318541s | 0.9522x | MATCH |
| series_converge | 0.000664s | 0.000221s | 3.0072x | 0.000564s | 0.000529s | 1.0658x | MATCH |
| global_lifetime | 0.025178s | 0.054424s | 0.4626x | 0.024130s | 0.054454s | 0.4431x | MATCH |
| deep_recursion | 0.000356s | 0.000511s | 0.6962x | 0.000348s | 0.000380s | 0.9158x | MATCH |
| arena_churn | 0.032183s | 0.066962s | 0.4806x | 0.032411s | 0.065109s | 0.4978x | MATCH |
| linked_list | 0.801973s | 1.533390s | 0.5230x | 0.800262s | 1.543285s | 0.5185x | MATCH |
| hash_ops | 0.725893s | 0.661186s | 1.0979x | 0.724125s | 0.643357s | 1.1255x | MATCH |
| hash_ops_idio | 1.926564s | 0.686441s | 2.8066x | 1.873019s | 0.707091s | 2.6489x | MATCH |
| enemy_swarm | 0.094815s | 0.105771s | 0.8964x | 0.090318s | 0.106974s | 0.8443x | MATCH |
| recommender | 0.011038s | 0.011104s | 0.9940x | 0.011887s | 0.011168s | 1.0644x | MATCH |
| ws_frame | 0.011959s | 0.012117s | 0.9870x | 0.012737s | 0.012990s | 0.9805x | MATCH |
| fsm_dispatch | 0.142304s | 0.153109s | 0.9294x | 0.140982s | 0.154490s | 0.9126x | MATCH |
| arena_bump | 0.359985s | 0.048590s | 7.4086x | 0.360252s | 0.049440s | 7.2866x | MATCH |
| spsc_ring | 0.161165s | 0.071582s | 2.2515x | 0.167314s | 0.073114s | 2.2884x | MATCH |
| bridge_glue | done |  |  | done |  |  | MATCH |
| bridge_multi | done |  |  | done |  |  | PASS |

## Follow-up measurements

Both sides of the two winner changes, fannkuch_redux and recommender,
had identical executable hashes across builds. In 18 more rounds rotating
parent, candidate and C at 50,000,000 with output equality, wall medians in
seconds were 0.050655, 0.054056, 0.047073 and 0.015244, 0.016104, 0.015349
respectively. These wall measurements use a different clock from the table.
There is no demonstrated code generation improvement on these workloads.

In disposable parent arena_bump LLVM we removed one region enter and three
leaves in bump_fill. We relinked both variants with clang -O3 -flto
-march=native -ffp-contract=off -fdata-sections -ffunction-sections
-Wl,--gc-sections and lib/runtime/briev_rt.c with -lm. Outputs matched C
at 5,000,001 and 50,000,000. Six alternating rounds at the latter bound
gave mean wall times of 0.340046 s for the relink, 0.310583 s for the
trial, 0.052545 s for C and 0.362067 s for the original harness binary.
The roughly 9% reduction against the matched relink leaves a large gap.
It provides no lifetime proof. No region calls were removed in production.

The separate debug interpreter probe measured 6,144 field reads per case.
Net evaluation time for the last of 32 fields fell from 21.61 ms to 6.33 ms
and the first from 18.84 ms to 3.11 ms. For two fields the respective pairs
were 9.10 to 4.83 ms and 7.80 to 4.02 ms. These are individual debug runs
of `measure_named_field_index_lookup_vs_receiver_eval`. They do not measure
native throughput or end-to-end compilation speed.
