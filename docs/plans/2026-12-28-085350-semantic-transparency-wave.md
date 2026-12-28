---
schema: "codex-work-plan/v1"
created_at: "2026-12-28T08:53:50+01:00"
timezone: "Europe/Amsterdam"
status: "in progress"
baseline_commit: "315d524fec285c66e7896f63173ffed0ba02b6f4"
supersedes: []
superseded_by: []
related: []
---

# semantic-transparency-wave

## Purpose

Deliver the approved six workstreams in three verification waves from 315d524fe.

## Approach and alternatives

Start with value identity and effects, conditional ownership, cost baselines, contract provenance, environment registration and application controls. Reject blanket region removal and cache trust. Measure actual linked IR before optimization. Preserve written truth, list predicates, strategy semantics, existing commentary and unrelated work.

Use a positive step magnitude and separate update direction. A signed delta would change existing consumers that rely on a positive magnitude. Reject a progress claim if the guard and update disagree or another assignment can overwrite the step. A reversed guard producing a bounded fact, a lost ordinary countdown or AST/HIR disagreement falsifies this design. Preserve comments on fallback selection. Check both frontend graphs and downstream consumers before broadening recognition.

## Scope and documentation

The [roadmap](../ROADMAP.md) owns priority and status. Follow the [previous proof batch](2026-12-28-073614-proof-driven-native-batch.md). Sequence dependent changes after disproof cases. Each row is an assignment group, not a completion claim.

| Group | Assignments | Evidence required |
| --- | --- | --- |
| HIR | 1 declaration identity, 2 direction and control flow, 3 reads through arguments, 4 invalidation, 5 backend authority | Compare src/analysis and src/hir transition graphs, fact layer, descriptors and emitted guards. Update hir-authority and BUGS. |
| Ownership | 6 conditional moves, 7 interior views, 8 cleanup on exit, 9 ambiguity diagnostics, 10 delayed readers | Opposite and overlapping paths, release counts and complete matching plans. |
| Compilation | 11 module resolution, 12 proof reuse, 13 Rust build and test cost | Compare cold and warm runs with changed dependencies and unchanged coverage. |
| Native efficiency | 14 accelerator fallback, 15 field invariance, 16 region costs, 17 aggregate destinations, 18 independent trials | Require linked A/B equality before timing, reject mixed losses and stale proofs. |
| Language | 19 contract sides, 20 verification and tooling, 21 frame effects, 22 environment imports | Distinguish omission from truth, round trip lists, retain existing intrinsics. Synchronize SPEC, tutorial, BEAST and highlighting when enabled. |
| Qualification | 23 native replay and AssemBLOCK, 24 Rubedo | Pin revisions, compare outputs, report browser, CPU and real device coverage separately. |

## Verification

- Focused disproof and controls, clean runtime tables before and after performance changes, build, quick, conformance, Praetor, full workspace, applicable device and application checks, remote and hosted verification. Update roadmap, architecture, bugs, tutorial and SPEC where behavior changes.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-28T08:53:50+01:00 — Plan created before implementation.

## 09:10 Amsterdam — first correctness slice

DeepSeek V4.1 Flash supplied ten analyses and implementation proposals. The two graph reviews and a separate challenge identified direction, step and discarded conjunct risks. Agnes Flash independently distinguished bit rank from arithmetic step. A suggestion that a modular decrement of one can skip a representable target was incorrect. No arithmetic wrap assumption licenses an ordered comparison. The compiler implementation and results below were checked locally.

- A new HIR fact test on the old compiler reported a proven increasing loop for `count < 8` with `count = count - 1`. Its two positive controls passed before the contradiction failed. The revised test also covers resets, bit decay and skipped non-equality bounds.
- With optimization simulation disabled and a runtime seed, linked LLVM used a strict less-than and a synthetic +1 update for a countdown and an inclusive upper bound. The countdown was empty and 0 through 3 ended at 2. A false conjunct still printed four times. These are native wrong-output bugs. The six native controls in [transition parity](../../tests/hir_transition_graph_parity.rs) passed in both frontend modes after the corrections. A mutation test replaces the descriptor comparison alone.
- Conservative transitive read provenance remains necessary until the two LLVM consumers have an independent alias proof. The boundary summary by itself lacks the place identities required for conditional consumption. The contract proposals need rollback for nested list literals and authored-side information across every writer. These are follow-up assignments.
- Validation uses cargo build, bash scripts/gate.sh quick, cargo nextest run -p briev-compiler --lib -E 'test(~conformance_sweep)' --no-tests fail, bash scripts/gate.sh full and Praetor over affected directories. Logs stay outside the tree under the wave's private cache. No changes to language syntax, pin or GPU kernel code.

## Runtime qualification

Clean release archives of 315d524fe and the candidate, one repetition per arm with concurrent builds. These are provisional correctness runs. Do not rank speed using these samples. Each ratio divides Briev time by C time for the matching arm. A dash indicates no comparable C timing. Both arms passed all 44 checks.

| Program | Before Briev | Before C | Ratio | Candidate Briev | Candidate C | Ratio | Output |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| ring_buffer | 0.068474s | 0.082222s | 0.8327x | 0.069406s | 0.069262s | 1.0020x | MATCH |
| float_math | 0.057815s | 0.098407s | 0.5875x | 0.048673s | 0.097838s | 0.4974x | MATCH |
| float_math_nonzero | 0.196790s | 0.181173s | 1.0861x | 0.162750s | 0.182237s | 0.8930x | MATCH |
| sparse_dispatch | 0.061493s | 0.056437s | 1.0895x | 0.062153s | 0.054541s | 1.1395x | MATCH |
| print_loop | 0.034669s | 0.060302s | 0.5749x | 0.031073s | 0.053616s | 0.5795x | MATCH |
| nbody_newton | 4.872998s | 7.310879s | 0.6665x | 4.935408s | 7.343065s | 0.6721x | MATCH |
| nbody_newton_accel | 0.868328s | 0.132838s | 6.5367x | 1.248924s | 0.101636s | 12.2882x | MATCH |
| nbody_sqrt | 2.421337s | 3.306038s | 0.7323x | 2.417155s | 3.299530s | 0.7325x | MATCH |
| nbody_sqrt_idio | 1.889888s | 2.334914s | 0.8094x | 1.876253s | 2.052617s | 0.9140x | MATCH |
| fasta | 0.270711s | 0.342260s | 0.7909x | 0.236873s | 0.291803s | 0.8117x | MATCH |
| fannkuch_redux | 0.066849s | 0.062089s | 1.0766x | 0.059326s | 0.061984s | 0.9571x | MATCH |
| mandelbrot | 0.734890s | 0.638368s | 1.1512x | 0.740960s | 0.677174s | 1.0941x | MATCH |
| kalman_filter_runtime | 0.446204s | 0.513600s | 0.8687x | 0.477321s | 0.481878s | 0.9905x | MATCH |
| knucleotide | 0.246942s | 0.243627s | 1.0136x | 0.231284s | 0.205933s | 1.1231x | MATCH |
| cancel_math | 0.053880s | 0.062321s | 0.8645x | 0.047742s | 0.067853s | 0.7036x | MATCH |
| bit_clear | — | — | — | — | — | — | MATCH |
| queue_drain | 0.091643s | 0.082112s | 1.1160x | 0.100329s | 0.081309s | 1.2339x | MATCH |
| queue_drain_sym | 0.033552s | 0.050363s | 0.6662x | 0.032172s | 0.056623s | 0.5681x | MATCH |
| queue_drain_idio | 0.214404s | - | N/A | 0.232048s | - | N/A | PASS |
| stack_push_pop | 0.070876s | 0.067916s | 1.0435x | 0.072105s | 0.067646s | 1.0659x | MATCH |
| interval_step | 0.067807s | 0.068178s | 0.9945x | 0.068055s | 0.067544s | 1.0075x | MATCH |
| telemetry_stream | 0.165515s | 0.187213s | 0.8840x | 0.155566s | 0.158612s | 0.9807x | MATCH |
| pid_control | 0.367799s | 0.363226s | 1.0125x | 0.359165s | 0.345679s | 1.0390x | MATCH |
| matrix_pipeline | 0.328982s | 0.294727s | 1.1162x | 0.303287s | 0.276467s | 1.0970x | MATCH |
| accumulator_flush | 0.101992s | 0.176423s | 0.5781x | 0.086944s | 0.137012s | 0.6345x | MATCH |
| sweep_sparse | 0.205299s | 0.195270s | 1.0513x | 0.184168s | 0.193988s | 0.9493x | MATCH |
| sweep_mid | 0.185042s | 0.190721s | 0.9702x | 0.165573s | 0.184521s | 0.8973x | MATCH |
| sweep_dense | 0.379379s | 0.412305s | 0.9201x | 0.366018s | 0.379394s | 0.9647x | MATCH |
| sweep_arr | 0.357511s | 0.374834s | 0.9537x | 0.377601s | 0.391890s | 0.9635x | MATCH |
| series_converge | — | — | — | — | — | — | MATCH |
| global_lifetime | 0.071491s | 0.077671s | 0.9204x | 0.064267s | 0.068170s | 0.9427x | MATCH |
| deep_recursion | — | — | — | — | — | — | MATCH |
| arena_churn | 0.039671s | 0.068069s | 0.5828x | 0.040321s | 0.060487s | 0.6666x | MATCH |
| linked_list | 1.855993s | 1.902457s | 0.9755x | 1.843853s | 1.833557s | 1.0056x | MATCH |
| hash_ops | 1.017331s | 0.905476s | 1.1235x | 0.803139s | 0.843249s | 0.9524x | MATCH |
| hash_ops_idio | 0.782975s | 0.759361s | 1.0310x | 0.724380s | 0.726035s | 0.9977x | MATCH |
| enemy_swarm | 0.117995s | 0.136557s | 0.8640x | 0.118620s | 0.143365s | 0.8273x | MATCH |
| recommender | 0.013970s | 0.016086s | 0.8684x | 0.016329s | 0.014148s | 1.1541x | MATCH |
| ws_frame | 0.060951s | 0.070097s | 0.8695x | 0.059044s | 0.068424s | 0.8629x | MATCH |
| fsm_dispatch | 0.184173s | 0.194506s | 0.9468x | 0.183473s | 0.202074s | 0.9079x | MATCH |
| arena_bump | 0.359804s | 0.163008s | 2.2072x | 0.423491s | 0.191241s | 2.2144x | MATCH |
| spsc_ring | 0.188966s | 0.080657s | 2.3428x | 0.239778s | 0.092872s | 2.5818x | MATCH |
| bridge_glue | — | — | — | — | — | — | PASS |
| bridge_multi | — | — | — | — | — | — | PASS |

All 42 emitted benchmark LLVM files were byte-identical across the two clean archives. The six native controls exercise behavior outside that corpus. No benchmark-specific path was added.

## Application controls and review

Rubedo 50d7cb3 passed a1_fixture, a3_parity, a4_parity, a5_governor, a6_kv_parity and a8_swa_mask. The Escha QKV GPU driver produced 10,240 finite FP32 partials identical to the Python reference. A second execution recorded two synchronous device commands and produced identical bytes. NVML reported a library mismatch, so no utilization or memory claims follow. The oracle fixture dry run checked eight fixtures without invoking the live engine. End-to-end token parity and throughput remain separate obligations.

Praetor counts against 315d524fe were 397 → 389 in analysis, 149 → 149 in HIR, 573 → 573 in LLVM including 52 → 52 in loop_engine, and zero for tests. These are outstanding diagnostics. The large LLVM generation function gained two lines and its reported cognitive complexity fell from 1796 to 1786.

AssemBLOCK 404e198 passed its isolated build, portrait Academy through Chapter 14, and all 58 reported browser checks. The application pin was left intact. The first quick run found a test expecting resets to retain a canonical shape. The revised test requires rejection before shape creation and independently exercises the final unit-step check with the old proven fact against a changed body. Only test code changed after the application and runtime runs.
