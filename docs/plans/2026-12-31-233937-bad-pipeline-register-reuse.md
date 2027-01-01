---
schema: "codex-work-plan/v1"
created_at: "2026-12-31T23:39:37+01:00"
timezone: "Europe/Amsterdam"
status: "active"
baseline_commit: "9d7e0ebd70a0312936a6dae9e252110e629cff26"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-31-231636-bad-wide-masked-pipelines.md"]
---

# bad-pipeline-register-reuse

## Purpose

Reduce repeated RHS loads in BAD-009 table pipelines while preserving mask suppression and forward overlap.

## Approach and alternatives

Measure clean runtime suite and representative emitted loops. Plan bounded register reuse by future use, keep broadcasts across groups and refresh arrays per enabled group or lane. Document scratch ownership and ledger decisions.

- Caching array data across groups breaks alias and mask contracts. Avoid new stack traffic and callee saves. Preserve existing small direct ABI.

## Scope and documentation

Table lowering and register planning, tests, architecture and roadmap. Retain shared target and local preview for reuse. Private stage35 evidence.

## Verification

- Disprove via unchanged repeated operand load counts, new spills, wrong arithmetic under pressure, guard page faults, alias divergence, or ABI corruption. Before and after runtime suite, debug/release native and QEMU, build, quick, conformance, IR, matrix, wasm, browser, local site, links, Clippy, Praetor and secrets.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-31T23:39:37+01:00 — Plan created before implementation.

- 2027-01-01T00:01:15+01:00 — DeepSeek Flash supplied the next-use planner draft and separate ABI review. Integrated dense input indices, bounded future-use selection and vector broadcast preloads. On [a] = [a] |> ADD [b] |> MUL 3 |> XOR [c] |> SUB [b] |> ADD 3 |> MUL [c], table reads per SIMD group fell from six to two on x86-64 and ARM64, per scalar lane from six to four on x86-64 and three on ARM64 and RV64. Masked scalar x86 keeps its scratch path. Native x86-64 alternating 21 pairs of 10000 calls on 4096 words, validating each output against C, median process CPU 47.6285 ms before and 35.9443 ms after, all pairs faster. No cross-target speed claim. Focused 31 tests, 144 randomized programs and 30 pressure tests passed. Stage35 evidence includes measure, ab, samples, run, kernel, gates.sh, validate and site/run. Optional bridge_multi missing Node koffi.

## Runtime suite

The clean release at 9d7e0ebd7 built the baseline binaries before editing
the compiler. Both runs use the repository runtime harness with default
geometry. These general Briev workloads do not exercise the standalone
assembly adapter. Timings are observations on a shared host. Separate
native leaf measurements above exercise the changed path directly.

| Benchmark | Before Briev | Before C | Before ratio | Before check | After Briev | After C | After ratio | After check |
|---|---|---|---|---|---|---|---|---|
| ring_buffer | 0.073399s | 0.082096s | 0.8940x | MATCH | 0.072061s | 0.072234s | 0.9976x | MATCH |
| float_math | 0.054797s | 0.090318s | 0.6067x | MATCH | 0.053879s | 0.091501s | 0.5888x | MATCH |
| float_math_nonzero | 0.180372s | 0.187494s | 0.9620x | MATCH | 0.161511s | 0.183826s | 0.8786x | MATCH |
| sparse_dispatch | 0.052636s | 0.049761s | 1.0577x | MATCH | 0.060866s | 0.059815s | 1.0175x | MATCH |
| print_loop | 0.028654s | 0.053188s | 0.5387x | MATCH | 0.033380s | 0.062108s | 0.5374x | MATCH |
| nbody_newton | 4.903221s | 7.325574s | 0.6693x | MATCH | 4.833279s | 7.261344s | 0.6656x | MATCH |
| nbody_newton_accel | 0.960881s | 0.124614s | 7.7108x | MATCH | 0.937572s | 0.130631s | 7.1772x | MATCH |
| nbody_sqrt | 2.488320s | 3.355472s | 0.7415x | MATCH | 2.536419s | 3.301096s | 0.7683x | MATCH |
| nbody_sqrt_idio | 1.962173s | 2.045882s | 0.9590x | MATCH | 1.839132s | 2.031652s | 0.9052x | MATCH |
| fasta | 0.232087s | 0.299876s | 0.7739x | MATCH | 0.248812s | 0.305891s | 0.8134x | MATCH |
| fannkuch_redux | 0.065617s | 0.060204s | 1.0899x | MATCH | 0.067040s | 0.061881s | 1.0833x | MATCH |
| mandelbrot | 0.733652s | 0.669023s | 1.0966x | MATCH | 0.742278s | 0.678760s | 1.0935x | MATCH |
| kalman_filter_runtime | 0.492836s | 0.544168s | 0.9056x | MATCH | 0.468851s | 0.482690s | 0.9713x | MATCH |
| knucleotide | 0.247583s | 0.250513s | 0.9883x | MATCH | 0.224112s | 0.214985s | 1.0424x | MATCH |
| cancel_math | 0.062450s | 0.076486s | 0.8164x | MATCH | 0.050807s | 0.069921s | 0.7266x | MATCH |
| bit_clear |  |  |  | MATCH |  |  |  | MATCH |
| queue_drain | 0.100979s | 0.081329s | 1.2416x | MATCH | 0.094185s | 0.079842s | 1.1796x | MATCH |
| queue_drain_sym | 0.028680s | 0.050939s | 0.5630x | MATCH | 0.034403s | 0.057862s | 0.5945x | MATCH |
| queue_drain_idio | 0.226241s | - | N/A | PASS | 0.204418s | - | N/A | PASS |
| stack_push_pop | 0.071928s | 0.067578s | 1.0643x | MATCH | 0.069379s | 0.064576s | 1.0743x | MATCH |
| interval_step | 0.073144s | 0.072514s | 1.0086x | MATCH | 0.068625s | 0.068486s | 1.0020x | MATCH |
| telemetry_stream | 0.169776s | 0.199124s | 0.8526x | MATCH | 0.163838s | 0.175922s | 0.9313x | MATCH |
| pid_control | 0.421593s | 0.394609s | 1.0683x | MATCH | 0.365052s | 0.366206s | 0.9968x | MATCH |
| matrix_pipeline | 0.305634s | 0.290009s | 1.0538x | MATCH | 0.300797s | 0.284609s | 1.0568x | MATCH |
| accumulator_flush | 0.093062s | 0.150956s | 0.6164x | MATCH | 0.098216s | 0.143126s | 0.6862x | MATCH |
| sweep_sparse | 0.189398s | 0.175867s | 1.0769x | MATCH | 0.190448s | 0.185498s | 1.0266x | MATCH |
| sweep_mid | 0.167626s | 0.202866s | 0.8262x | MATCH | 0.176879s | 0.173410s | 1.0199x | MATCH |
| sweep_dense | 0.364651s | 0.392004s | 0.9302x | MATCH | 0.375008s | 0.390122s | 0.9612x | MATCH |
| sweep_arr | 0.372176s | 0.392573s | 0.9480x | MATCH | 0.374363s | 0.392153s | 0.9546x | MATCH |
| series_converge |  |  |  | MATCH |  |  |  | MATCH |
| global_lifetime | 0.064810s | 0.079457s | 0.8156x | MATCH | 0.067801s | 0.076338s | 0.8881x | MATCH |
| deep_recursion |  |  |  | MATCH |  |  |  | MATCH |
| arena_churn | 0.034462s | 0.062679s | 0.5498x | MATCH | 0.040611s | 0.067734s | 0.5995x | MATCH |
| linked_list | 2.152021s | 2.401199s | 0.8962x | MATCH | 1.859193s | 1.826818s | 1.0177x | MATCH |
| hash_ops | 1.166556s | 1.080285s | 1.0798x | MATCH | 1.040160s | 0.961804s | 1.0814x | MATCH |
| hash_ops_idio | 0.888308s | 0.901862s | 0.9849x | MATCH | 0.776430s | 0.735955s | 1.0549x | MATCH |
| enemy_swarm | 0.105286s | 0.133320s | 0.7897x | MATCH | 0.106623s | 0.127699s | 0.8349x | MATCH |
| recommender | 0.013353s | 0.012387s | 1.0780x | MATCH | 0.017568s | 0.015587s | 1.1270x | MATCH |
| ws_frame | 0.061216s | 0.061867s | 0.9894x | MATCH | 0.067770s | 0.066878s | 1.0133x | MATCH |
| fsm_dispatch | 0.165290s | 0.216151s | 0.7646x | MATCH | 0.171239s | 0.178577s | 0.9589x | MATCH |
| arena_bump | 0.364362s | 0.174889s | 2.0833x | MATCH | 0.366654s | 0.175803s | 2.0855x | MATCH |
| spsc_ring | 0.206386s | 0.108987s | 1.8936x | MATCH | 0.205900s | 0.083394s | 2.4690x | MATCH |
| bridge_glue |  |  |  | PASS |  |  |  | PASS |
| bridge_multi |  |  |  | UNAVAILABLE |  |  |  | UNAVAILABLE |
