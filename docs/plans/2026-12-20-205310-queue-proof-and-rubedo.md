---
schema: "codex-work-plan/v1"
created_at: "2026-12-20T20:53:10+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "311f44f94dacf0020bba45349fb0c4f00d9595b3"
supersedes: []
superseded_by: []
related: []
---

# queue-proof-and-rubedo

## Purpose

General queue size store forwarding proof, arena frame audit and Rubedo #334 follow-up at 311f44f94

## Approach and alternatives

Use actual emitted IR, disprove unsafe aliasing, preserve traps, ownership and atomic effects. Keep consumer edits isolated. Prefer HIR facts over backend guesses.

- No alternative selected yet; record any material tradeoff before implementation.

## Scope and documentation

Identify affected files, contracts and documentation before implementation.

## Verification

- Require controlled runtime and compilation comparison, focused negative controls, quick, conformance, full, device parity for GPU changes. Preserve docs and update architecture.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-20T20:53:10+01:00 — Plan created before implementation.

## 20:55 CET working decision

First verify the consumer at the current compiler revision. Compare GGUF header-relative offsets to file length, word and shift semantics to CUDA, raw float transfers and matched FP32 stages to an independent CPU calculation. Correct the consumer host, oracle, kernel and handoff together if confirmed. Preserve other sessions' source and exclude generated model data from publication. Reject changing the compiler to accommodate wrong buffer sizes or arithmetic. Keep Briev rules and existing rationale intact. For the compiler, test alias metadata and ownership frame eligibility independently. Reject a proof on any escaping alias, unknown effect, missing coverage or failed parity. Record findings here and in architecture docs for any changed compiler contracts. No production speed change without the full baseline and verification above.

## 21:06 CET baseline at 311f44f94

Isolated release runtime suite, BOUND=1000000, BENCH_REPS=8. Short runs are diagnostic only.

```
║ Benchmark                 ║ Briev      ║ C          ║ Ratio    ║ Winner ║ Correct   ║
║ ring_buffer               ║ 0.044161s  ║ 0.047361s  ║ 0.9324x  ║ Briev  ║ MATCH     ║
║ float_math                ║ 0.001007s  ║ 0.001671s  ║ 0.6024x  ║ Briev  ║ MATCH     ║
║ float_math_nonzero        ║ 0.003073s  ║ 0.004067s  ║ 0.7557x  ║ Briev  ║ MATCH     ║
║ sparse_dispatch           ║ 0.001124s  ║ 0.001331s  ║ 0.8447x  ║ Briev  ║ MATCH     ║
║ print_loop                ║ 0.000613s  ║ 0.001141s  ║ 0.5371x  ║ Briev  ║ MATCH     ║
║ nbody_newton              ║ 0.086083s  ║ 0.125804s  ║ 0.6843x  ║ Briev  ║ MATCH     ║
║ nbody_newton_accel        ║ 1.278198s  ║ 0.094141s  ║ 13.5774x ║ C      ║ MATCH     ║
║ nbody_sqrt                ║ 0.044060s  ║ 0.060093s  ║ 0.7332x  ║ Briev  ║ MATCH     ║
║ nbody_sqrt_idio           ║ 0.048069s  ║ 0.036522s  ║ 1.3162x  ║ C      ║ MATCH     ║
║ fasta                     ║ 0.004361s  ║ 0.005830s  ║ 0.7480x  ║ Briev  ║ MATCH     ║
║ fannkuch_redux            ║ 0.001174s  ║ 0.001409s  ║ 0.8329x  ║ Briev  ║ MATCH     ║
║ mandelbrot                ║ 0.013770s  ║ 0.012188s  ║ 1.1298x  ║ C      ║ MATCH     ║
║ kalman_filter_runtime     ║ 0.008924s  ║ 0.009655s  ║ 0.9243x  ║ Briev  ║ MATCH     ║
║ knucleotide               ║ 0.004361s  ║ 0.004105s  ║ 1.0624x  ║ C      ║ MATCH     ║
║ cancel_math               ║ 0.001233s  ║ 0.001390s  ║ 0.8868x  ║ Briev  ║ MATCH     ║
║ bit_clear                 ║ 0.000309s  ║ 0.000377s  ║ 0.8180x  ║ Briev  ║ MATCH     ║
║ queue_drain               ║ 0.000586s  ║ 0.001347s  ║ 0.4351x  ║ Briev  ║ MATCH     ║
║ queue_drain_sym           ║ 0.000761s  ║ 0.001339s  ║ 0.5681x  ║ Briev  ║ MATCH     ║
║ queue_drain_idio          ║ 0.004278s  ║ 0.001066s  ║ 4.0108x  ║ C      ║ MATCH     ║
║ stack_push_pop            ║ 0.000424s  ║ 0.001291s  ║ 0.3282x  ║ Briev  ║ MATCH     ║
║ interval_step             ║ 0.001796s  ║ 0.001457s  ║ 1.2328x  ║ C      ║ MATCH     ║
║ telemetry_stream          ║ 0.003047s  ║ 0.003274s  ║ 0.9307x  ║ Briev  ║ MATCH     ║
║ pid_control               ║ 0.006423s  ║ 0.006456s  ║ 0.9949x  ║ Briev  ║ MATCH     ║
║ matrix_pipeline           ║ 0.005312s  ║ 0.004732s  ║ 1.1225x  ║ C      ║ MATCH     ║
║ accumulator_flush         ║ 0.001919s  ║ 0.002451s  ║ 0.7831x  ║ Briev  ║ MATCH     ║
║ sweep_sparse              ║ 0.003484s  ║ 0.003918s  ║ 0.8894x  ║ Briev  ║ MATCH     ║
║ sweep_mid                 ║ 0.003466s  ║ 0.003378s  ║ 1.0262x  ║ C      ║ MATCH     ║
║ sweep_dense               ║ 0.006791s  ║ 0.006648s  ║ 1.0215x  ║ C      ║ MATCH     ║
║ sweep_arr                 ║ 0.007504s  ║ 0.006822s  ║ 1.1001x  ║ C      ║ MATCH     ║
║ series_converge           ║ 0.000170s  ║ 0.000246s  ║ 0.6916x  ║ Briev  ║ MATCH     ║
║ global_lifetime           ║ 0.000843s  ║ 0.001275s  ║ 0.6612x  ║ Briev  ║ MATCH     ║
║ deep_recursion            ║ 0.000464s  ║ 0.000140s  ║ 3.3075x  ║ C      ║ MATCH     ║
║ arena_churn               ║ 0.000957s  ║ 0.002429s  ║ 0.3938x  ║ Briev  ║ MATCH     ║
║ linked_list               ║ 0.017395s  ║ 0.031902s  ║ 0.5453x  ║ Briev  ║ MATCH     ║
║ hash_ops                  ║ 0.016497s  ║ 0.013445s  ║ 1.2270x  ║ C      ║ MATCH     ║
║ hash_ops_idio             ║ 0.039246s  ║ 0.014148s  ║ 2.7739x  ║ C      ║ MATCH     ║
║ enemy_swarm               ║ 0.002080s  ║ 0.002528s  ║ 0.8225x  ║ Briev  ║ MATCH     ║
║ recommender               ║ 0.012636s  ║ 0.011012s  ║ 1.1475x  ║ C      ║ MATCH     ║
║ ws_frame                  ║ 0.010909s  ║ 0.011725s  ║ 0.9305x  ║ Briev  ║ MATCH     ║
║ fsm_dispatch              ║ 0.003043s  ║ 0.003077s  ║ 0.9888x  ║ Briev  ║ MATCH     ║
║ arena_bump                ║ 0.011610s  ║ 0.000880s  ║ 13.1955x ║ C      ║ MATCH     ║
║ spsc_ring                 ║ 0.004052s  ║ 0.001551s  ║ 2.6127x  ║ C      ║ MATCH     ║
║ bridge_glue               ║ done       ║            ║          ║        ║ MATCH     ║
║ bridge_multi              ║ done       ║            ║          ║        ║ PASS      ║
```

## 21:10 CET implementation and falsification

DeepSeek Flash traced the arena frames to a possible return image. Both
walks now omit only the synthetic image for a direct Type::Ptr result,
retaining handle tracking. The new test failed on the old compiler because
both borrowed and allocated pointers transferred. Its positive control
requires real allocation transfer and a caller region. See the [memory
contract](../architecture/llvm-memory-management.md). The earlier [IR
experiment](2026-12-20-195059-receiver-ports-and-runtime.md) motivated this
trial. Check the real arena loop for remaining frames before claiming a win.

The Flash queue experiment attached a distinct alias scope to eight header
accesses and excluded that scope from the two payload accesses in actual
IR. Using the repository LTO command and identical outputs at 5, 16385,
5000001 and 50000001, nine rotating child user CPU measurements at the
last bound averaged 0.177253 s original, 0.075561 s annotated and
0.046903 s C. This improves the loop but falls short of parity. The separate
backing allocation in this example does not license a global type rule.
Keep the experiment out of production until HIR can establish both
allocation identities and their stability across intervening writes.

The #334 consumer now runs the actual 10240-output projection. Its own
repository holds the fixture and verification record. No compiler import
changes were needed. Verification here uses cargo build, Praetor on changed
directories, the two Kani alias harnesses, quick, complementary conformance
and full. Local evidence directory /tmp/briev-opt.UTGAsjVv.

## 21:19 CET candidate runtime suite

Same parameters and inputs as the baseline. Kani was active during the candidate run. Treat short measurements as provisional.

```
║ Benchmark                 ║ Briev      ║ C          ║ Ratio    ║ Winner ║ Correct   ║
║ ring_buffer               ║ 0.077008s  ║ 0.077089s  ║ 0.9990x  ║ Briev  ║ MATCH     ║
║ float_math                ║ 0.001332s  ║ 0.001369s  ║ 0.9730x  ║ Briev  ║ MATCH     ║
║ float_math_nonzero        ║ 0.003049s  ║ 0.003594s  ║ 0.8483x  ║ Briev  ║ MATCH     ║
║ sparse_dispatch           ║ 0.002016s  ║ 0.002026s  ║ 0.9953x  ║ Briev  ║ MATCH     ║
║ print_loop                ║ 0.001018s  ║ 0.001771s  ║ 0.5751x  ║ Briev  ║ MATCH     ║
║ nbody_newton              ║ 0.092929s  ║ 0.131875s  ║ 0.7047x  ║ Briev  ║ MATCH     ║
║ nbody_newton_accel        ║ 1.296597s  ║ 0.092538s  ║ 14.0115x ║ C      ║ MATCH     ║
║ nbody_sqrt                ║ 0.045259s  ║ 0.055348s  ║ 0.8177x  ║ Briev  ║ MATCH     ║
║ nbody_sqrt_idio           ║ 0.046308s  ║ 0.044381s  ║ 1.0434x  ║ C      ║ MATCH     ║
║ fasta                     ║ 0.004526s  ║ 0.007239s  ║ 0.6253x  ║ Briev  ║ MATCH     ║
║ fannkuch_redux            ║ 0.001992s  ║ 0.002195s  ║ 0.9073x  ║ Briev  ║ MATCH     ║
║ mandelbrot                ║ 0.017115s  ║ 0.016453s  ║ 1.0402x  ║ C      ║ MATCH     ║
║ kalman_filter_runtime     ║ 0.010578s  ║ 0.011306s  ║ 0.9357x  ║ Briev  ║ MATCH     ║
║ knucleotide               ║ 0.003600s  ║ 0.003763s  ║ 0.9567x  ║ Briev  ║ MATCH     ║
║ cancel_math               ║ 0.002069s  ║ 0.001888s  ║ 1.0955x  ║ C      ║ MATCH     ║
║ bit_clear                 ║ 0.000571s  ║ 0.000514s  ║ 1.1104x  ║ C      ║ MATCH     ║
║ queue_drain               ║ 0.001309s  ║ 0.001955s  ║ 0.6695x  ║ Briev  ║ MATCH     ║
║ queue_drain_sym           ║ 0.000916s  ║ 0.001737s  ║ 0.5272x  ║ Briev  ║ MATCH     ║
║ queue_drain_idio          ║ 0.004360s  ║ 0.001123s  ║ 3.8840x  ║ C      ║ MATCH     ║
║ stack_push_pop            ║ 0.000441s  ║ 0.001284s  ║ 0.3436x  ║ Briev  ║ MATCH     ║
║ interval_step             ║ 0.001359s  ║ 0.001169s  ║ 1.1634x  ║ C      ║ MATCH     ║
║ telemetry_stream          ║ 0.002744s  ║ 0.002986s  ║ 0.9188x  ║ Briev  ║ MATCH     ║
║ pid_control               ║ 0.006330s  ║ 0.006243s  ║ 1.0139x  ║ C      ║ MATCH     ║
║ matrix_pipeline           ║ 0.005374s  ║ 0.004944s  ║ 1.0868x  ║ C      ║ MATCH     ║
║ accumulator_flush         ║ 0.001497s  ║ 0.002993s  ║ 0.5004x  ║ Briev  ║ MATCH     ║
║ sweep_sparse              ║ 0.003161s  ║ 0.003149s  ║ 1.0039x  ║ C      ║ MATCH     ║
║ sweep_mid                 ║ 0.002824s  ║ 0.002724s  ║ 1.0366x  ║ C      ║ MATCH     ║
║ sweep_dense               ║ 0.006059s  ║ 0.006353s  ║ 0.9537x  ║ Briev  ║ MATCH     ║
║ sweep_arr                 ║ 0.006160s  ║ 0.006315s  ║ 0.9754x  ║ Briev  ║ MATCH     ║
║ series_converge           ║ 0.000577s  ║ 0.000137s  ║ 4.1975x  ║ C      ║ MATCH     ║
║ global_lifetime           ║ 0.001029s  ║ 0.001144s  ║ 0.8993x  ║ Briev  ║ MATCH     ║
║ deep_recursion            ║ 0.000273s  ║ 0.000481s  ║ 0.5678x  ║ Briev  ║ MATCH     ║
║ arena_churn               ║ 0.000539s  ║ 0.001407s  ║ 0.3835x  ║ Briev  ║ MATCH     ║
║ linked_list               ║ 0.018470s  ║ 0.035521s  ║ 0.5200x  ║ Briev  ║ MATCH     ║
║ hash_ops                  ║ 0.026650s  ║ 0.024235s  ║ 1.0996x  ║ C      ║ MATCH     ║
║ hash_ops_idio             ║ 0.039278s  ║ 0.014101s  ║ 2.7854x  ║ C      ║ MATCH     ║
║ enemy_swarm               ║ 0.002102s  ║ 0.001768s  ║ 1.1887x  ║ C      ║ MATCH     ║
║ recommender               ║ 0.012232s  ║ 0.012885s  ║ 0.9493x  ║ Briev  ║ MATCH     ║
║ ws_frame                  ║ 0.013026s  ║ 0.011466s  ║ 1.1360x  ║ C      ║ MATCH     ║
║ fsm_dispatch              ║ 0.003460s  ║ 0.003867s  ║ 0.8948x  ║ Briev  ║ MATCH     ║
║ arena_bump                ║ 0.007379s  ║ 0.001361s  ║ 5.4211x  ║ C      ║ MATCH     ║
║ spsc_ring                 ║ 0.003664s  ║ 0.001683s  ║ 2.1768x  ║ C      ║ MATCH     ║
║ bridge_glue               ║ done       ║            ║          ║        ║ MATCH     ║
║ bridge_multi              ║ done       ║            ║          ║        ║ PASS      ║
```

The actual release IR drops all three hooks from arena_alloc. The linked
LTO binary inlines the allocator. The caller still enters an iteration
region, even with the reset inlined in a separate control. Nine alternating
50,000,001-step runs with the same four output checks as the queue averaged
0.613705 s before, 0.384808 s after and 0.060259 s C. These are provisional
under concurrent verifier load. The caller needs a separate allocation
provenance audit. Keep that region until the proof is available.

## 22:10 CET diagnostic amendment

The first full run exposed an explanation regression. An earlier root's
generic classification hid the actual interior-address escape. DeepSeek's
shared merge now selects the first barrier explanation over a non-barrier
reason while preserving the barrier union. The unchanged reclaim_explain
test passed on rerun and checks that requesting explanations leaves IR
unchanged. The two refreshed skeletons lost only region operations and
register renumbering. The two alias Kani harnesses remain unverified.
The first consumed nearly 12 GB without finishing and was stopped to
protect host capacity. Praetor still reports directory-wide diagnostics.
