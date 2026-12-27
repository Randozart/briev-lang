---
schema: "codex-work-plan/v1"
created_at: "2026-12-27T20:55:41+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "a73006f1121d0de83b4c327b6dea91363ea31033"
supersedes: []
superseded_by: []
related: []
---

# Field-specific ownership notifications

## Purpose

Test whether unrelated field writes drive repeated ownership reads on a73006f11. Preserve all points-to, release and emission decisions.

## Approach and alternatives

Compare exact field subscriptions against current root notifications. Reject extra state if page work and wall time do not improve. Keep raw writes and late roots complete. No language changes.

Direct borrowed merges would still visit every root. Field-specific timestamps could reduce merges but enlarge every root. Start with sparse reader subscriptions in a disposable compiler.

## Scope and documentation

Limit the candidate to src/hir/reclamation/worklist.rs. Keep the epoch and alias input rules, independent root state and ready ordering. Preserve existing rationale. Update the roadmap and HIR authority if adopted. SPEC and application code stay unchanged.

## Verification

- Clean release runtime tables before and after, generated IR comparison, delayed alias and sweep controls, exact application and release decisions, build, quick, conformance, Praetor, full before push.

## Results and evidence

Local evidence key briev-fields.DWRCNag3. Baseline and candidate use BENCH_REPS=1 for coverage, with no speed claims from single runtime samples.

## Change history

- 2026-12-27T20:55:41+01:00 — Plan created before implementation.

## 20:56 CET · Controls and rejection criteria

Follow [ownership propagation](2026-12-27-194920-ownership-edge-propagation-and-parallel-qualification.md).
The prior split attributed 10,886,706,562 source pages to temporary
field reads and 56,945,999 to merging their results. Raw reads used
2,076,742,950 and 8,269,595 respectively. Thus 99.5% of read pages
were consumed inside the temporary union. This does not tell us how
often an unrelated write caused a wakeup.

Keep the old solver as a control in an isolated checkout. Compare
exact reclamation, tuple and frame decisions, generated output, work
counts and phase timing on the frozen application. Use the same
compiler settings for each arm. The compiler analysis is the measured
work. A generated IR difference is a failure, even if timing improves.
Exercise negative controls for missing matching-field and raw wakeups.
Keep the existing 192 sweep cases and add independent field names.
Record results even when a candidate is rejected.

## 21:03 CET · Clean baseline

One sample per timed row under concurrent test load. Use these results for coverage only.

```text
║ Benchmark                 ║ Briev      ║ C          ║ Ratio    ║ Winner ║ Correct   ║
║ ring_buffer               ║ 0.070528s  ║ 0.070423s  ║ 1.0014x  ║ C      ║ MATCH     ║
║ float_math                ║ 0.052882s  ║ 0.080786s  ║ 0.6545x  ║ Briev  ║ MATCH     ║
║ float_math_nonzero        ║ 0.166397s  ║ 0.182286s  ║ 0.9128x  ║ Briev  ║ MATCH     ║
║ sparse_dispatch           ║ 0.052208s  ║ 0.048968s  ║ 1.0661x  ║ C      ║ MATCH     ║
║ print_loop                ║ 0.030806s  ║ 0.050547s  ║ 0.6094x  ║ Briev  ║ MATCH     ║
║ nbody_newton              ║ 4.888670s  ║ 7.310093s  ║ 0.6687x  ║ Briev  ║ MATCH     ║
║ nbody_newton_accel        ║ 0.895611s  ║ 0.118602s  ║ 7.5513x  ║ C      ║ MATCH     ║
║ nbody_sqrt                ║ 2.423429s  ║ 3.301498s  ║ 0.7340x  ║ Briev  ║ MATCH     ║
║ nbody_sqrt_idio           ║ 1.935662s  ║ 2.169642s  ║ 0.8921x  ║ Briev  ║ MATCH     ║
║ fasta                     ║ 0.225497s  ║ 0.318490s  ║ 0.7080x  ║ Briev  ║ MATCH     ║
║ fannkuch_redux            ║ 0.055564s  ║ 0.069704s  ║ 0.7971x  ║ Briev  ║ MATCH     ║
║ mandelbrot                ║ 0.778524s  ║ 0.664443s  ║ 1.1716x  ║ C      ║ MATCH     ║
║ kalman_filter_runtime     ║ 0.489777s  ║ 0.481173s  ║ 1.0178x  ║ C      ║ MATCH     ║
║ knucleotide               ║ 0.208241s  ║ 0.204527s  ║ 1.0181x  ║ C      ║ MATCH     ║
║ cancel_math               ║ 0.052850s  ║ 0.061762s  ║ 0.8557x  ║ Briev  ║ MATCH     ║
║ bit_clear                 ║            ║            ║          ║ correctness-only ║ MATCH     ║
║ queue_drain               ║ 0.084396s  ║ 0.071605s  ║ 1.1786x  ║ C      ║ MATCH     ║
║ queue_drain_sym           ║ 0.028300s  ║ 0.050704s  ║ 0.5581x  ║ Briev  ║ MATCH     ║
║ queue_drain_idio          ║ 0.198207s  ║ -          ║ N/A      ║ native ║ PASS      ║
║ stack_push_pop            ║ 0.059298s  ║ 0.060553s  ║ 0.9792x  ║ Briev  ║ MATCH     ║
║ interval_step             ║ 0.075049s  ║ 0.057482s  ║ 1.3056x  ║ C      ║ MATCH     ║
║ telemetry_stream          ║ 0.150058s  ║ 0.160103s  ║ 0.9372x  ║ Briev  ║ MATCH     ║
║ pid_control               ║ 0.354485s  ║ 0.372380s  ║ 0.9519x  ║ Briev  ║ MATCH     ║
║ matrix_pipeline           ║ 0.296684s  ║ 0.283693s  ║ 1.0457x  ║ C      ║ MATCH     ║
║ accumulator_flush         ║ 0.093157s  ║ 0.151575s  ║ 0.6145x  ║ Briev  ║ MATCH     ║
║ sweep_sparse              ║ 0.185476s  ║ 0.173059s  ║ 1.0717x  ║ C      ║ MATCH     ║
║ sweep_mid                 ║ 0.165861s  ║ 0.170215s  ║ 0.9744x  ║ Briev  ║ MATCH     ║
║ sweep_dense               ║ 0.363593s  ║ 0.378391s  ║ 0.9608x  ║ Briev  ║ MATCH     ║
║ sweep_arr                 ║ 0.369005s  ║ 0.396626s  ║ 0.9303x  ║ Briev  ║ MATCH     ║
║ series_converge           ║            ║            ║          ║ correctness-only ║ MATCH     ║
║ global_lifetime           ║ 0.066613s  ║ 0.066025s  ║ 1.0089x  ║ C      ║ MATCH     ║
║ deep_recursion            ║            ║            ║          ║ correctness-only ║ MATCH     ║
║ arena_churn               ║ 0.035534s  ║ 0.058580s  ║ 0.6065x  ║ Briev  ║ MATCH     ║
║ linked_list               ║ 1.944026s  ║ 1.912308s  ║ 1.0165x  ║ C      ║ MATCH     ║
║ hash_ops                  ║ 0.829179s  ║ 0.724021s  ║ 1.1452x  ║ C      ║ MATCH     ║
║ hash_ops_idio             ║ 0.662632s  ║ 0.662544s  ║ 1.0001x  ║ C      ║ MATCH     ║
║ enemy_swarm               ║ 0.118397s  ║ 0.117051s  ║ 1.0114x  ║ C      ║ MATCH     ║
║ recommender               ║ 0.010448s  ║ 0.012393s  ║ 0.8430x  ║ Briev  ║ MATCH     ║
║ ws_frame                  ║ 0.057562s  ║ 0.054926s  ║ 1.0479x  ║ C      ║ MATCH     ║
║ fsm_dispatch              ║ 0.155613s  ║ 0.165115s  ║ 0.9424x  ║ Briev  ║ MATCH     ║
║ arena_bump                ║ 0.355282s  ║ 0.160893s  ║ 2.2081x  ║ C      ║ MATCH     ║
║ spsc_ring                 ║ 0.183801s  ║ 0.079295s  ║ 2.3179x  ║ C      ║ MATCH     ║
║ bridge_glue               ║            ║            ║          ║ bridge ║ PASS      ║
║ bridge_multi              ║            ║            ║          ║ bridge ║ PASS      ║
```

## 21:18 CET · Reject per-field subscription maps

DeepSeek V4.1 Flash proposed the implementation and independently
challenged its cost. I tested a disposable build using the original
worklist as the control. The candidate kept one raw reader set and a
BTreeMap from borrowed field names to reader sets per subscribed base
and per observed root. Each late root inherited all those sets.
A field write woke all whole-memory readers, including CopyMemory, plus
its own field readers. Raw writes woke every set. The sparse ready queue,
epoch handling and source growth rules stayed unchanged.

For reproduction, use a single release executable containing both
worklists. Select the arm at Graph::solve. Immediately after
Registered::solve_with_plans, serialize the complete reclamation,
tuple placement and region frame records with pretty Debug formatting.
Use BRIEV_PHASE_TIMINGS=1 and compile the frozen AssemBLOCK index.rbv
with build --llvm in a fresh output directory per arm. Check all 89
input digests before each invocation. The address-space cap was 24 GiB
and the timeout was 900 seconds. Elapsed seconds come from the parent
monotonic clock and peak KiB from RUSAGE_CHILDREN. Solver seconds are
summed over roots and may overlap across workers.

| Run | Source pages | Union calls | Solve seconds | Wall seconds | Peak KiB |
|---|---:|---:|---:|---:|---:|
| Original 1 | 13,707,950,984 | 316,907,314 | 91.000 | 123.489 | 1,489,072 |
| Field 1 | 13,659,915,413 | 346,154,990 | 100.361 | 127.353 | 1,603,700 |
| Field 2 | 13,659,915,413 | 346,154,990 | 101.448 | 128.471 | 1,604,304 |
| Original 2 | 13,707,950,984 | 316,907,314 | 89.954 | 122.942 | 1,493,340 |

Every arm covered 2,030 roots. Direct byte comparisons matched in
all four runs. SHA-256 digests were
`d8987016a99252d7bda2ebb3d451935208baa3b3068ad0aaa83da2e70f0e0cb0`
for the three plans together and
`b45fa2abc37817a1229b5dffb34e0ee6b292dba6b9029f20bd394421359682b0`
for emitted LLVM IR.

The page reduction was 0.35%. Union calls grew 9.2%, mean elapsed
time grew 3.8% and mean peak memory grew about 110 MiB. The additional
subscription unions count toward the total. These measurements do not
isolate the number of unrelated notifications. The first control
overlapped the full gate and the last overlapped a test build. Two
samples per arm are insufficient to estimate a general slowdown, but
neither run supports adopting this structure. The worklist stays unchanged.

Next isolate the cost of merging many roots for a single field read.
Compare borrowing disjoint destinations directly with skipping unchanged
root contributions. A direct merge still scans every contributing page.
Preserve self-aliases, raw writes, container filtering and old contents
on newly discovered roots. A changed plan or emitted module rejects the
candidate even if it is faster.

## 21:21 CET · Disproof checks and runtime coverage

The experimental worklist passed six focused tests including the
original 192 sweep cases and 96 additional cases with two distinct
fields. Disabling matching-field wakeups failed the exact queue and
field payload tests. Disabling raw notifications to field readers
failed the same queue test and the raw payload test. All six passed
after restoration. The temporary test code and instrumentation were
isolated from production. The rejected experiment makes no change to
the compiler, its public contracts or the verification gates.

Both runtime tables recorded 41 MATCH and three PASS results. The
candidate used the field arm of the same diagnostic executable as
the A/B comparison, with plan serialization disabled. The second
runtime run overlapped the focused tests. Neither table establishes
a performance change in emitted programs. The full gate on the
published baseline passed 5,886 tests with 26 skipped. Quick,
conformance and Praetor would be required for a production code
change. Only the decision record and roadmap changed here.

```text
║ Benchmark                 ║ Briev      ║ C          ║ Ratio    ║ Winner ║ Correct   ║
║ ring_buffer               ║ 0.080520s  ║ 0.084298s  ║ 0.9551x  ║ Briev  ║ MATCH     ║
║ float_math                ║ 0.058667s  ║ 0.099932s  ║ 0.5870x  ║ Briev  ║ MATCH     ║
║ float_math_nonzero        ║ 0.195233s  ║ 0.204362s  ║ 0.9553x  ║ Briev  ║ MATCH     ║
║ sparse_dispatch           ║ 0.061799s  ║ 0.051340s  ║ 1.2037x  ║ C      ║ MATCH     ║
║ print_loop                ║ 0.033323s  ║ 0.060918s  ║ 0.5470x  ║ Briev  ║ MATCH     ║
║ nbody_newton              ║ 4.931670s  ║ 7.338166s  ║ 0.6720x  ║ Briev  ║ MATCH     ║
║ nbody_newton_accel        ║ 0.843961s  ║ 0.155882s  ║ 5.4141x  ║ C      ║ MATCH     ║
║ nbody_sqrt                ║ 3.129268s  ║ 3.293097s  ║ 0.9502x  ║ Briev  ║ MATCH     ║
║ nbody_sqrt_idio           ║ 2.021177s  ║ 2.205214s  ║ 0.9165x  ║ Briev  ║ MATCH     ║
║ fasta                     ║ 0.227387s  ║ 0.297810s  ║ 0.7635x  ║ Briev  ║ MATCH     ║
║ fannkuch_redux            ║ 0.055317s  ║ 0.081119s  ║ 0.6819x  ║ Briev  ║ MATCH     ║
║ mandelbrot                ║ 0.881633s  ║ 0.695905s  ║ 1.2668x  ║ C      ║ MATCH     ║
║ kalman_filter_runtime     ║ 0.436971s  ║ 0.465087s  ║ 0.9395x  ║ Briev  ║ MATCH     ║
║ knucleotide               ║ 0.208163s  ║ 0.232451s  ║ 0.8955x  ║ Briev  ║ MATCH     ║
║ cancel_math               ║ 0.047505s  ║ 0.056022s  ║ 0.8479x  ║ Briev  ║ MATCH     ║
║ bit_clear                 ║            ║            ║          ║ correctness-only ║ MATCH     ║
║ queue_drain               ║ 0.083496s  ║ 0.071626s  ║ 1.1657x  ║ C      ║ MATCH     ║
║ queue_drain_sym           ║ 0.027746s  ║ 0.047792s  ║ 0.5805x  ║ Briev  ║ MATCH     ║
║ queue_drain_idio          ║ 0.225202s  ║ -          ║ N/A      ║ native ║ PASS      ║
║ stack_push_pop            ║ 0.064180s  ║ 0.060673s  ║ 1.0578x  ║ C      ║ MATCH     ║
║ interval_step             ║ 0.068319s  ║ 0.066601s  ║ 1.0257x  ║ C      ║ MATCH     ║
║ telemetry_stream          ║ 0.144867s  ║ 0.143781s  ║ 1.0075x  ║ C      ║ MATCH     ║
║ pid_control               ║ 0.330611s  ║ 0.318560s  ║ 1.0378x  ║ C      ║ MATCH     ║
║ matrix_pipeline           ║ 0.300695s  ║ 0.291449s  ║ 1.0317x  ║ C      ║ MATCH     ║
║ accumulator_flush         ║ 0.158291s  ║ 0.161425s  ║ 0.9805x  ║ Briev  ║ MATCH     ║
║ sweep_sparse              ║ 0.204288s  ║ 0.197533s  ║ 1.0341x  ║ C      ║ MATCH     ║
║ sweep_mid                 ║ 0.164831s  ║ 0.192286s  ║ 0.8572x  ║ Briev  ║ MATCH     ║
║ sweep_dense               ║ 0.380658s  ║ 0.385839s  ║ 0.9865x  ║ Briev  ║ MATCH     ║
║ sweep_arr                 ║ 0.369228s  ║ 0.384580s  ║ 0.9600x  ║ Briev  ║ MATCH     ║
║ series_converge           ║            ║            ║          ║ correctness-only ║ MATCH     ║
║ global_lifetime           ║ 0.058201s  ║ 0.077777s  ║ 0.7483x  ║ Briev  ║ MATCH     ║
║ deep_recursion            ║            ║            ║          ║ correctness-only ║ MATCH     ║
║ arena_churn               ║ 0.039795s  ║ 0.067892s  ║ 0.5861x  ║ Briev  ║ MATCH     ║
║ linked_list               ║ 1.880603s  ║ 1.754729s  ║ 1.0717x  ║ C      ║ MATCH     ║
║ hash_ops                  ║ 0.856211s  ║ 0.724832s  ║ 1.1812x  ║ C      ║ MATCH     ║
║ hash_ops_idio             ║ 0.729328s  ║ 0.653156s  ║ 1.1166x  ║ C      ║ MATCH     ║
║ enemy_swarm               ║ 0.101557s  ║ 0.137103s  ║ 0.7407x  ║ Briev  ║ MATCH     ║
║ recommender               ║ 0.017180s  ║ 0.012945s  ║ 1.3271x  ║ C      ║ MATCH     ║
║ ws_frame                  ║ 0.060363s  ║ 0.070520s  ║ 0.8559x  ║ Briev  ║ MATCH     ║
║ fsm_dispatch              ║ 0.183298s  ║ 0.198005s  ║ 0.9257x  ║ Briev  ║ MATCH     ║
║ arena_bump                ║ 0.374793s  ║ 0.176060s  ║ 2.1287x  ║ C      ║ MATCH     ║
║ spsc_ring                 ║ 0.185052s  ║ 0.078797s  ║ 2.3484x  ║ C      ║ MATCH     ║
║ bridge_glue               ║            ║            ║          ║ bridge ║ PASS      ║
║ bridge_multi              ║            ║            ║          ║ bridge ║ PASS      ║
```
