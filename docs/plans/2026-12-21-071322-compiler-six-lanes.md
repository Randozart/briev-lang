---
schema: "codex-work-plan/v1"
created_at: "2026-12-21T07:13:22+01:00"
timezone: "Europe/Amsterdam"
status: "implemented"
baseline_commit: "1cddf13ced3986ed17efbd45e1681343fa2ea78e"
supersedes: []
superseded_by: []
related: []
---

# compiler-six-lanes

## Purpose

Resolve Wasm boot and compile time configuration, audit #287 and measure queue, arena and compilation costs

## Approach and alternatives

Reproduce #332 in a browser and reduce against native. Require explicit compile inputs for #323. Test alias and lifetime hypotheses on linked IR before changing emission.


## Scope and documentation


## Verification

- Browser control, cache invalidation, matched output and timings, build, quick, conformance, Praetor, full for shared analysis

## Results and evidence


## Change history

- 2026-12-21T07:13:22+01:00 — Plan created before implementation.

Baseline 1cddf13ce passed all four remote checks. Related
[previous device and alias experiments](2026-12-20-225117-arena-queue-device.md).
Do not grant all region allocations noalias or drop helpers on syntax alone.
Reject any optimization if it changes output, breaks ownership, or lacks a
reproducible linked win. Measure clean runtime suite before performance edits.
Keep diagnostics and rationale with the relevant frontend or backend. Update
SPEC and architecture notes for accepted contracts. Audit roadmap evidence
against closed child issues. Private consumer timing stays local.

## 07:20 CET baseline and first change

Measure sharing HIR registration tables on owner clones. The root solver
must keep constraints and specialized definitions private. Compare byte
identical LLVM and elapsed build time over alternating 46-program sweeps.
Reject if there is drift or no reproducible gain. The runtime baseline uses
the release compiler, BOUND=1000000 and BENCH_REPS=8.

```
║ Benchmark                 ║ Briev      ║ C          ║ Ratio    ║ Winner ║ Correct   ║
║ ring_buffer               ║ 0.047651s  ║ 0.044672s  ║ 1.0667x  ║ C      ║ MATCH     ║
║ float_math                ║ 0.001130s  ║ 0.001465s  ║ 0.7716x  ║ Briev  ║ MATCH     ║
║ float_math_nonzero        ║ 0.003336s  ║ 0.003338s  ║ 0.9992x  ║ Briev  ║ MATCH     ║
║ sparse_dispatch           ║ 0.001234s  ║ 0.001425s  ║ 0.8661x  ║ Briev  ║ MATCH     ║
║ print_loop                ║ 0.000898s  ║ 0.001084s  ║ 0.8285x  ║ Briev  ║ MATCH     ║
║ nbody_newton              ║ 0.082535s  ║ 0.124572s  ║ 0.6626x  ║ Briev  ║ MATCH     ║
║ nbody_newton_accel        ║ 1.187532s  ║ 0.094896s  ║ 12.5141x ║ C      ║ MATCH     ║
║ nbody_sqrt                ║ 0.043211s  ║ 0.059466s  ║ 0.7267x  ║ Briev  ║ MATCH     ║
║ nbody_sqrt_idio           ║ 0.047367s  ║ 0.039033s  ║ 1.2135x  ║ C      ║ MATCH     ║
║ fasta                     ║ 0.004462s  ║ 0.005522s  ║ 0.8081x  ║ Briev  ║ MATCH     ║
║ fannkuch_redux            ║ 0.001450s  ║ 0.001195s  ║ 1.2139x  ║ C      ║ MATCH     ║
║ mandelbrot                ║ 0.013190s  ║ 0.012087s  ║ 1.0913x  ║ C      ║ MATCH     ║
║ kalman_filter_runtime     ║ 0.009652s  ║ 0.009051s  ║ 1.0663x  ║ C      ║ MATCH     ║
║ knucleotide               ║ 0.004291s  ║ 0.004029s  ║ 1.0650x  ║ C      ║ MATCH     ║
║ cancel_math               ║ 0.001406s  ║ 0.001140s  ║ 1.2336x  ║ C      ║ MATCH     ║
║ bit_clear                 ║ 0.000403s  ║ 0.000458s  ║ 0.8788x  ║ Briev  ║ MATCH     ║
║ queue_drain               ║ 0.000268s  ║ 0.000997s  ║ 0.2690x  ║ Briev  ║ MATCH     ║
║ queue_drain_sym           ║ 0.000436s  ║ 0.001043s  ║ 0.4184x  ║ Briev  ║ MATCH     ║
║ queue_drain_idio          ║ 0.003865s  ║ 0.001174s  ║ 3.2931x  ║ C      ║ MATCH     ║
║ stack_push_pop            ║ 0.000452s  ║ 0.001349s  ║ 0.3351x  ║ Briev  ║ MATCH     ║
║ interval_step             ║ 0.001542s  ║ 0.001347s  ║ 1.1446x  ║ C      ║ MATCH     ║
║ telemetry_stream          ║ 0.003020s  ║ 0.003136s  ║ 0.9629x  ║ Briev  ║ MATCH     ║
║ pid_control               ║ 0.007031s  ║ 0.007071s  ║ 0.9944x  ║ Briev  ║ MATCH     ║
║ matrix_pipeline           ║ 0.005211s  ║ 0.004947s  ║ 1.0534x  ║ C      ║ MATCH     ║
║ accumulator_flush         ║ 0.001856s  ║ 0.002252s  ║ 0.8240x  ║ Briev  ║ MATCH     ║
║ sweep_sparse              ║ 0.003669s  ║ 0.003406s  ║ 1.0772x  ║ C      ║ MATCH     ║
║ sweep_mid                 ║ 0.003234s  ║ 0.003324s  ║ 0.9730x  ║ Briev  ║ MATCH     ║
║ sweep_dense               ║ 0.007150s  ║ 0.007312s  ║ 0.9778x  ║ Briev  ║ MATCH     ║
║ sweep_arr                 ║ 0.006966s  ║ 0.007156s  ║ 0.9735x  ║ Briev  ║ MATCH     ║
║ series_converge           ║ 0.000464s  ║ 0.000305s  ║ 1.5203x  ║ C      ║ MATCH     ║
║ global_lifetime           ║ 0.000668s  ║ 0.001381s  ║ 0.4833x  ║ Briev  ║ MATCH     ║
║ deep_recursion            ║ 0.000166s  ║ 0.000149s  ║ 1.1088x  ║ C      ║ MATCH     ║
║ arena_churn               ║ 0.000580s  ║ 0.001133s  ║ 0.5119x  ║ Briev  ║ MATCH     ║
║ linked_list               ║ 0.020256s  ║ 0.034272s  ║ 0.5910x  ║ Briev  ║ MATCH     ║
║ hash_ops                  ║ 0.015971s  ║ 0.014338s  ║ 1.1139x  ║ C      ║ MATCH     ║
║ hash_ops_idio             ║ 0.037512s  ║ 0.013218s  ║ 2.8380x  ║ C      ║ MATCH     ║
║ enemy_swarm               ║ 0.002312s  ║ 0.002549s  ║ 0.9070x  ║ Briev  ║ MATCH     ║
║ recommender               ║ 0.011562s  ║ 0.010464s  ║ 1.1050x  ║ C      ║ MATCH     ║
║ ws_frame                  ║ 0.013366s  ║ 0.011830s  ║ 1.1298x  ║ C      ║ MATCH     ║
║ fsm_dispatch              ║ 0.003312s  ║ 0.003288s  ║ 1.0073x  ║ C      ║ MATCH     ║
║ arena_bump                ║ 0.007712s  ║ 0.001051s  ║ 7.3383x  ║ C      ║ MATCH     ║
║ spsc_ring                 ║ 0.003879s  ║ 0.001952s  ║ 1.9873x  ║ C      ║ MATCH     ║
║ bridge_glue               ║ done       ║            ║          ║        ║ MATCH     ║
║ bridge_multi              ║ done       ║            ║          ║        ║ PASS      ║
```

## 07:25 CET issue audit and decisions

DeepSeek Flash reviewed six public briefs. Local Kintsugi handled the
consumer address and device excerpts. Independent verification corrected
an incomplete roadmap assessment and distinguished the documented build
input operation from a generator rewrite.

* #332 trapped at unwrap in Chromium. The caller returned an error after
  the exclusive bound 2^32 became zero. Computing the bound and remaining
  length in Int64 passed all 11 native address and machine tests. The
  expanded browser probe reported seed 1 after the capability, initial
  RGBA and write checks. AssemBLOCK 7277e78 stays local. A separate literal
  diagnostic needs contextual width, including explicit wider targets.
* #323 closed. The two build-input tests passed, including denial, absent
  values, all four Q18 variables and rebuilds. The independent warm test
  executable cache regression passed. Retain the existing EnvGet$ capability
  and keep migration of Rubedo's generator separate.
* #287 closed as a tracking issue. All 14 children are closed. Closure
  reflects accepted design decisions as well as shipped features.

| Issue | Verification or decision |
| --- | --- |
| [#273](https://github.com/Randozart/briev-lang/issues/273#issuecomment-7817444305) | Ordered handoff, no additional phase primitive |
| [#274](https://github.com/Randozart/briev-lang/issues/274#issuecomment-7842830315) | Typed pointer and slice mutation |
| [#275](https://github.com/Randozart/briev-lang/issues/275#issuecomment-7845573267) | Affine disjoint regions, no general thread-local claim |
| [#276](https://github.com/Randozart/briev-lang/issues/276#issuecomment-7812787309) | Address and element atomics |
| [#277](https://github.com/Randozart/briev-lang/issues/277#issuecomment-7786009296) | Automatic inlining and pointer provenance |
| [#278](https://github.com/Randozart/briev-lang/issues/278#issuecomment-7822996300) | Reactor tracing and stall diagnostics |
| [#279](https://github.com/Randozart/briev-lang/issues/279#issuecomment-7776079296) | Explicit stdout flush |
| [#280](https://github.com/Randozart/briev-lang/issues/280#issuecomment-7886280080) | Two resident sizes, 101 completed kernels, one projection upload |
| [#281](https://github.com/Randozart/briev-lang/issues/281#issuecomment-7842831648) | Byte ports, host and IR qualification |
| [#282](https://github.com/Randozart/briev-lang/issues/282#issuecomment-7801114599) | Analysis explanations |
| [#283](https://github.com/Randozart/briev-lang/issues/283) | ENV and TIMEOUT in tests/tier2_test_runner.rs |
| [#284](https://github.com/Randozart/briev-lang/issues/284#issuecomment-7779920315) | Device kernel guide and GEMV mapping |
| [#285](https://github.com/Randozart/briev-lang/issues/285#issuecomment-7782542510) | Bit conversions and floating-point policy |
| [#286](https://github.com/Randozart/briev-lang/issues/286#issuecomment-7781885654) | Byte conversion and string assembly |

A new queue IR experiment combined always-inline region allocation with
a separate adoption call and selected the original pointer on success.
The linked increment at offset 16 remained. A stored integer used later
to reconstruct the payload for cleanup cannot establish fresh ownership.
Reject blanket noalias. For the arena, resetting the user allocator and
printing remain separate triggers. The proposed effect model still roots
every print helper and therefore does not remove either trigger safely.
Leave both paths unchanged. Do not trade safety for an unproven timing.

The compilation worker identified a source copy, but this was unlikely
to dominate. A follow-up worker implemented shared HIR registration maps.
The universe and casts already used this approach. Keep interning local
to a compilation, write through Arc::make_mut, and preserve independent
owner solver state. Verify with a forced eager body clone, then test
the production path, all parity checks and generated LLVM.

## 07:28 CET compiler measurement

Four warm passes over the same 46 source files alternated launch order
within each pair and reversed it on each subsequent pass. Each invocation
emitted LLVM without linking. The 184 comparisons were byte identical.
Total time fell from 57.896 to 56.975 seconds (1.59%). Individual programs
varied in both directions. The copy reduction is small but repeatable.
Runtime timings below use the original harness settings. No runtime
improvement is claimed. Both suites passed all 44 output checks.

| Pass | Baseline seconds | Shared seconds |
| --- | ---: | ---: |
| 1 | 14.540 | 14.227 |
| 2 | 14.445 | 14.275 |
| 3 | 14.225 | 14.127 |
| 4 | 14.686 | 14.346 |

```
║ Benchmark                 ║ Briev      ║ C          ║ Ratio    ║ Winner ║ Correct   ║
║ ring_buffer               ║ 0.047789s  ║ 0.045453s  ║ 1.0514x  ║ C      ║ MATCH     ║
║ float_math                ║ 0.001424s  ║ 0.001482s  ║ 0.9611x  ║ Briev  ║ MATCH     ║
║ float_math_nonzero        ║ 0.003391s  ║ 0.003437s  ║ 0.9865x  ║ Briev  ║ MATCH     ║
║ sparse_dispatch           ║ 0.001292s  ║ 0.001128s  ║ 1.1454x  ║ C      ║ MATCH     ║
║ print_loop                ║ 0.000651s  ║ 0.001146s  ║ 0.5679x  ║ Briev  ║ MATCH     ║
║ nbody_newton              ║ 0.084652s  ║ 0.122607s  ║ 0.6904x  ║ Briev  ║ MATCH     ║
║ nbody_newton_accel        ║ 1.248891s  ║ 0.094138s  ║ 13.2665x ║ C      ║ MATCH     ║
║ nbody_sqrt                ║ 0.044582s  ║ 0.058446s  ║ 0.7628x  ║ Briev  ║ MATCH     ║
║ nbody_sqrt_idio           ║ 0.045322s  ║ 0.038089s  ║ 1.1899x  ║ C      ║ MATCH     ║
║ fasta                     ║ 0.004749s  ║ 0.005717s  ║ 0.8306x  ║ Briev  ║ MATCH     ║
║ fannkuch_redux            ║ 0.001594s  ║ 0.001182s  ║ 1.3492x  ║ C      ║ MATCH     ║
║ mandelbrot                ║ 0.013614s  ║ 0.012943s  ║ 1.0519x  ║ C      ║ MATCH     ║
║ kalman_filter_runtime     ║ 0.008949s  ║ 0.008962s  ║ 0.9985x  ║ Briev  ║ MATCH     ║
║ knucleotide               ║ 0.004169s  ║ 0.003755s  ║ 1.1104x  ║ C      ║ MATCH     ║
║ cancel_math               ║ 0.001667s  ║ 0.001558s  ║ 1.0700x  ║ C      ║ MATCH     ║
║ bit_clear                 ║ 0.000302s  ║ 0.000296s  ║ 1.0212x  ║ C      ║ MATCH     ║
║ queue_drain               ║ 0.000714s  ║ 0.001058s  ║ 0.6748x  ║ Briev  ║ MATCH     ║
║ queue_drain_sym           ║ 0.000862s  ║ 0.001185s  ║ 0.7280x  ║ Briev  ║ MATCH     ║
║ queue_drain_idio          ║ 0.003753s  ║ 0.001220s  ║ 3.0761x  ║ C      ║ MATCH     ║
║ stack_push_pop            ║ 0.000542s  ║ 0.001022s  ║ 0.5300x  ║ Briev  ║ MATCH     ║
║ interval_step             ║ 0.001523s  ║ 0.001224s  ║ 1.2437x  ║ C      ║ MATCH     ║
║ telemetry_stream          ║ 0.002680s  ║ 0.003078s  ║ 0.8707x  ║ Briev  ║ MATCH     ║
║ pid_control               ║ 0.006742s  ║ 0.007191s  ║ 0.9376x  ║ Briev  ║ MATCH     ║
║ matrix_pipeline           ║ 0.005232s  ║ 0.004730s  ║ 1.1063x  ║ C      ║ MATCH     ║
║ accumulator_flush         ║ 0.001849s  ║ 0.002693s  ║ 0.6865x  ║ Briev  ║ MATCH     ║
║ sweep_sparse              ║ 0.003572s  ║ 0.003176s  ║ 1.1246x  ║ C      ║ MATCH     ║
║ sweep_mid                 ║ 0.003288s  ║ 0.003526s  ║ 0.9326x  ║ Briev  ║ MATCH     ║
║ sweep_dense               ║ 0.006130s  ║ 0.006406s  ║ 0.9568x  ║ Briev  ║ MATCH     ║
║ sweep_arr                 ║ 0.007200s  ║ 0.007267s  ║ 0.9908x  ║ Briev  ║ MATCH     ║
║ series_converge           ║ 0.000232s  ║ 0.000234s  ║ 0.9904x  ║ Briev  ║ MATCH     ║
║ global_lifetime           ║ 0.000391s  ║ 0.001432s  ║ 0.2731x  ║ Briev  ║ MATCH     ║
║ deep_recursion            ║ 0.000385s  ║ 0.000367s  ║ 1.0487x  ║ C      ║ MATCH     ║
║ arena_churn               ║ 0.000578s  ║ 0.002116s  ║ 0.2733x  ║ Briev  ║ MATCH     ║
║ linked_list               ║ 0.018683s  ║ 0.034497s  ║ 0.5416x  ║ Briev  ║ MATCH     ║
║ hash_ops                  ║ 0.015208s  ║ 0.014777s  ║ 1.0292x  ║ C      ║ MATCH     ║
║ hash_ops_idio             ║ 0.039872s  ║ 0.015265s  ║ 2.6121x  ║ C      ║ MATCH     ║
║ enemy_swarm               ║ 0.002225s  ║ 0.002299s  ║ 0.9679x  ║ Briev  ║ MATCH     ║
║ recommender               ║ 0.012873s  ║ 0.010972s  ║ 1.1733x  ║ C      ║ MATCH     ║
║ ws_frame                  ║ 0.012962s  ║ 0.012071s  ║ 1.0739x  ║ C      ║ MATCH     ║
║ fsm_dispatch              ║ 0.003659s  ║ 0.004059s  ║ 0.9013x  ║ Briev  ║ MATCH     ║
║ arena_bump                ║ 0.008479s  ║ 0.001400s  ║ 6.0563x  ║ C      ║ MATCH     ║
║ spsc_ring                 ║ 0.003317s  ║ 0.001463s  ║ 2.2666x  ║ C      ║ MATCH     ║
║ bridge_glue               ║ done       ║            ║          ║        ║ MATCH     ║
║ bridge_multi              ║ done       ║            ║          ║        ║ PASS      ║
```

## 07:31 CET validation scope

The forced eager copy failed the body sharing assertion. Restoring the
candidate passed 43 focused HIR tests. Praetor reported the same 12
directory findings before and after. See the [ownership notes](../architecture/llvm-memory-management.md#hir-owner-analysis-2026-12-21).
The local CUDA trace confirmed synchronous upload, execute and readback
boundaries with token parity. A count does not measure wait time. Preserve
the immediate completion guarantee and measure batching before changing it.

Run cargo build, Praetor for src/hir/reclamation, the quick gate, nextest
conformance sweep, full workspace gate and bounded closed-region Kani
harness. Preserve logs in /tmp/briev-dec21.x3Ne19sR. The workload and IR
comparisons above apply to the release compiler built from the same
source. No change to source syntax, runtime ABI or ownership rules.
