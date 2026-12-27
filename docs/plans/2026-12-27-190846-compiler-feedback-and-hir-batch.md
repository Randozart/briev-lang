---
schema: "codex-work-plan/v1"
created_at: "2026-12-27T19:08:46+01:00"
timezone: "Europe/Amsterdam"
status: "in_progress"
baseline_commit: "cefd496ffbb38ea6f0645f4b18dbafe12004e70a"
supersedes: []
superseded_by: []
related: []
---

# Compiler feedback and HIR integration

## Purpose

Resume A1–E2 with independent assignments and sequenced integration. First remove wasted type registry copies and qualify lower-cost developer builds.

## Approach and alternatives

Use the F8 IR A/B and a fresh isolated runtime baseline, preserve ordinary Cargo outputs and debugging, and compare exact compiled output and test coverage. Keep changes separate from the other sessions.


## Scope and documentation

A1, A2, the B2 copy transfer and a C1 binding regression are the first integration group. The README, HIR authority, LLVM memory management and roadmap describe these boundaries. Later groups remain queued.

## Verification

- Run clean runtime tables before and after the compiler change, targeted clone probes, Cargo build, quick gate, conformance, Praetor and offline links. Reject divergent output or slower controlled builds.

## Results and evidence

The baseline and subsequent A/B records below preserve the one-sample results. The configuration is the runtime harness default except BENCH_REPS=1. Use the per-row bounds and flags in the retained logs.

## Change history

- 2026-12-27T19:08:46+01:00 — Plan created before implementation.

## 2026-12-27 19:09 CET · Integration order

The [F8 profile](2026-12-27-183817-rust-build-and-clone-investigation.md)
is the starting experiment. Its 1,024-element IR control removed 2,072
map clones while preserving bytes. Verify all 27 call sites including
the two named temporaries. Keep the kernel clone unless its separate
consumer proves redundant. Preserve the conversion rationale in helpers.
The [roadmap](../ROADMAP.md) remains the status index.

| Work | Decision and falsifier |
|---|---|
| A1 | Drop the unused registry parameter in LLVM conversion. Reject any changed IR or native result on the three F8 probes. Check the existing collection conversion test and unrelated calls. |
| A2 | Prefer an opt-in profile over replacing defaults. Keep assertions, overflow behavior, packaging and ordinary debug visibility. Check actual flags, artifacts and a native example. |
| A3–A5 | Audit static archive consumers, generic instantiations and integration target counts. Require controlled gains and identical test inventories before changing packaging, generic APIs or gates. |
| B1–B2 | Trace unchanged pages back to propagating edges. Require exact agreement with a full solver, including late readers, shared targets, reset and specialization. |
| B3–B4 | Extend typed emission after C5. Reuse typed summaries only after checking invalidation for changed providers and proof inputs. |
| C1–C5 | Start with stable binding and flow regressions. Unify transitive effects before licensing transformations. Independently corrupt an input to check refusal. Track register facts per function. |
| D1–D3 | Check one-sided contracts through tooling, then current-frame effects after C3. Test environment registry ambiguity and substitution separately. SPEC governs these changes. |
| E1–E2 | Keep CPU fallback eligibility tied to HIR evidence. Requalify native, applications and forced-device paths on named builds. A skipped device proves nothing. |

Use an isolated clean release and the runtime harness with one sample per
row as a correctness and regression screen before and after A1. Retain all
rows including failures. Do not rank speed from single samples. The profile
changes only Rust developer tooling. Document it in README. No language
contract changes in A1–A2. Record the helper boundary in architecture docs.
Keep external logs under cache key briev-next.wIZAOHb9. Refresh the
roadmap and check links before local commit. The remaining assignments
are queued until implementation and verification are evidenced.

## Baseline at cefd496ff

One sample per timed row on a shared host, provisional. The optional Koffi consumer was absent.

```text
║ Benchmark                 ║ Briev      ║ C          ║ Ratio    ║ Winner ║ Correct   ║
║ ring_buffer               ║ 0.076683s  ║ 0.073220s  ║ 1.0472x  ║ C      ║ MATCH     ║
║ float_math                ║ 0.049650s  ║ 0.082120s  ║ 0.6046x  ║ Briev  ║ MATCH     ║
║ float_math_nonzero        ║ 0.163309s  ║ 0.179960s  ║ 0.9074x  ║ Briev  ║ MATCH     ║
║ sparse_dispatch           ║ 0.050860s  ║ 0.048186s  ║ 1.0554x  ║ C      ║ MATCH     ║
║ print_loop                ║ 0.027852s  ║ 0.058523s  ║ 0.4759x  ║ Briev  ║ MATCH     ║
║ nbody_newton              ║ 5.449547s  ║ 7.291184s  ║ 0.7474x  ║ Briev  ║ MATCH     ║
║ nbody_newton_accel        ║ 0.907613s  ║ 0.100911s  ║ 8.9941x  ║ C      ║ MATCH     ║
║ nbody_sqrt                ║ 2.403500s  ║ 3.326736s  ║ 0.7224x  ║ Briev  ║ MATCH     ║
║ nbody_sqrt_idio           ║ 1.887088s  ║ 2.068616s  ║ 0.9122x  ║ Briev  ║ MATCH     ║
║ fasta                     ║ 0.232892s  ║ 0.336702s  ║ 0.6916x  ║ Briev  ║ MATCH     ║
║ fannkuch_redux            ║ 0.065948s  ║ 0.061324s  ║ 1.0754x  ║ C      ║ MATCH     ║
║ mandelbrot                ║ 0.749013s  ║ 0.676506s  ║ 1.1071x  ║ C      ║ MATCH     ║
║ kalman_filter_runtime     ║ 0.500554s  ║ 0.534469s  ║ 0.9365x  ║ Briev  ║ MATCH     ║
║ knucleotide               ║ 0.216055s  ║ 0.209825s  ║ 1.0296x  ║ C      ║ MATCH     ║
║ cancel_math               ║ 0.053618s  ║ 0.067629s  ║ 0.7928x  ║ Briev  ║ MATCH     ║
║ bit_clear                 ║            ║            ║          ║ correctness-only ║ MATCH     ║
║ queue_drain               ║ 0.102196s  ║ 0.082844s  ║ 1.2335x  ║ C      ║ MATCH     ║
║ queue_drain_sym           ║ 0.034610s  ║ 0.055896s  ║ 0.6191x  ║ Briev  ║ MATCH     ║
║ queue_drain_idio          ║ 0.219380s  ║ -          ║ N/A      ║ native ║ PASS      ║
║ stack_push_pop            ║ 0.069581s  ║ 0.068729s  ║ 1.0123x  ║ C      ║ MATCH     ║
║ interval_step             ║ 0.057370s  ║ 0.067663s  ║ 0.8478x  ║ Briev  ║ MATCH     ║
║ telemetry_stream          ║ 0.175322s  ║ 0.170903s  ║ 1.0258x  ║ C      ║ MATCH     ║
║ pid_control               ║ 0.379768s  ║ 0.350306s  ║ 1.0841x  ║ C      ║ MATCH     ║
║ matrix_pipeline           ║ 0.309605s  ║ 0.279273s  ║ 1.1086x  ║ C      ║ MATCH     ║
║ accumulator_flush         ║ 0.100093s  ║ 0.134295s  ║ 0.7453x  ║ Briev  ║ MATCH     ║
║ sweep_sparse              ║ 0.185422s  ║ 0.187416s  ║ 0.9893x  ║ Briev  ║ MATCH     ║
║ sweep_mid                 ║ 0.165945s  ║ 0.180020s  ║ 0.9218x  ║ Briev  ║ MATCH     ║
║ sweep_dense               ║ 0.375643s  ║ 0.381383s  ║ 0.9849x  ║ Briev  ║ MATCH     ║
║ sweep_arr                 ║ 0.366544s  ║ 0.392337s  ║ 0.9342x  ║ Briev  ║ MATCH     ║
║ series_converge           ║            ║            ║          ║ correctness-only ║ MATCH     ║
║ global_lifetime           ║ 0.068553s  ║ 0.067357s  ║ 1.0177x  ║ C      ║ MATCH     ║
║ deep_recursion            ║            ║            ║          ║ correctness-only ║ MATCH     ║
║ arena_churn               ║ 0.036956s  ║ 0.068081s  ║ 0.5428x  ║ Briev  ║ MATCH     ║
║ linked_list               ║ 1.856434s  ║ 1.825415s  ║ 1.0169x  ║ C      ║ MATCH     ║
║ hash_ops                  ║ 0.813368s  ║ 0.706963s  ║ 1.1505x  ║ C      ║ MATCH     ║
║ hash_ops_idio             ║ 0.661278s  ║ 0.635427s  ║ 1.0406x  ║ C      ║ MATCH     ║
║ enemy_swarm               ║ 0.098889s  ║ 0.117194s  ║ 0.8438x  ║ Briev  ║ MATCH     ║
║ recommender               ║ 0.012919s  ║ 0.014558s  ║ 0.8874x  ║ Briev  ║ MATCH     ║
║ ws_frame                  ║ 0.067132s  ║ 0.056143s  ║ 1.1957x  ║ C      ║ MATCH     ║
║ fsm_dispatch              ║ 0.170339s  ║ 0.187389s  ║ 0.9090x  ║ Briev  ║ MATCH     ║
║ arena_bump                ║ 0.420983s  ║ 0.186241s  ║ 2.2604x  ║ C      ║ MATCH     ║
║ spsc_ring                 ║ 0.200876s  ║ 0.095083s  ║ 2.1126x  ║ C      ║ MATCH     ║
║ bridge_glue               ║            ║            ║          ║ bridge ║ PASS      ║
║ bridge_multi              ║            ║            ║          ║ bridge ║ UNAVAILABLE ║
```

## 2026-12-27 19:16 CET · B2 transfer decision

Both graph implementations clone the source points and constant sets on
every Copy edge. An optimized scratch replay using the repository NodeSet
and BTreeSet compared 100,000 transfers per case in original, borrowed,
borrowed, original order. At 128 pages the borrowed runs took 209 ms
each versus 304 and 396 ms. At one page the figures were 1.6–1.7 versus
5.1–6.9 ms. Empty and 16-page cases also preserved values and change
counts. These are isolated costs. No application speedup follows from them.
Use one shared transfer for HIR and the reference graph. Keep self-edges
idempotent and preserve evaluation of all three fact families. Test both
index orders, late facts and repeated transfers against explicit expected
sets and the independent tree oracle. Reject any changed release decisions
or outputs. This removes temporary copies without introducing delta state.

## 2026-12-27 19:24 CET · First integration group

The baseline bridge_multi rerun passed with the documented Koffi 3.5.1
from the local package cache in the disposable checkout. A1 removed 21
direct clones, two locals and four empty arguments. The kernel clone is
independent. All 42 LLVM files were byte identical. The three F8 probes
also matched and passed all 12 native checks in each arm. The isolated
build started from cefd496ff. The concurrent merge through fb77908b5
affected web assets and fixtures but changed no compiler Rust sources.

DeepSeek supplied the opt-in profile and a nested guard regression.
The integrated test reads each enclosing binding in its shadow initializer.
GLM proposed the reduced conversion signature. The coordinator migrated
the callers and implemented the shared transfer. A suggested Cargo
inventory command was invalid. Cargo metadata independently identified
244 compiler integration targets and 10 verifier targets. Neither count
measures executed tests or relinks. A search found no direct use of
the package archive by filename in the tree. External users remain unknown,
so the profile keeps both crate types and all existing gate defaults.

The first dev-fast build took 96 s at six jobs on the shared host.
Verbose compiler flags showed debuginfo=1 and incremental compilation.
The rlib and archive were 325 and 447 MiB. The profile also compiled
the combined changes. The native counter printed 1 through 3 by default
and 1 through 5 with BRIEV_COUNT=5. All three combined dev-fast LLVM
probes matched the original release files byte for byte.

### LLVM change alone

Provisional timings under concurrent builds. Use the output checks
and IR comparisons for acceptance. No speed claim follows from these rows.

```text
║ Benchmark                 ║ Briev      ║ C          ║ Ratio    ║ Winner ║ Correct   ║
║ ring_buffer               ║ 0.066470s  ║ 0.069288s  ║ 0.9593x  ║ Briev  ║ MATCH     ║
║ float_math                ║ 0.049901s  ║ 0.097690s  ║ 0.5108x  ║ Briev  ║ MATCH     ║
║ float_math_nonzero        ║ 0.197123s  ║ 0.205304s  ║ 0.9601x  ║ Briev  ║ MATCH     ║
║ sparse_dispatch           ║ 0.062222s  ║ 0.047537s  ║ 1.3089x  ║ C      ║ MATCH     ║
║ print_loop                ║ 0.033051s  ║ 0.052093s  ║ 0.6344x  ║ Briev  ║ MATCH     ║
║ nbody_newton              ║ 4.907558s  ║ 7.362598s  ║ 0.6665x  ║ Briev  ║ MATCH     ║
║ nbody_newton_accel        ║ 0.935033s  ║ 0.113247s  ║ 8.2565x  ║ C      ║ MATCH     ║
║ nbody_sqrt                ║ 2.540376s  ║ 3.399449s  ║ 0.7472x  ║ Briev  ║ MATCH     ║
║ nbody_sqrt_idio           ║ 2.050046s  ║ 2.081785s  ║ 0.9847x  ║ Briev  ║ MATCH     ║
║ fasta                     ║ 0.257208s  ║ 0.293131s  ║ 0.8774x  ║ Briev  ║ MATCH     ║
║ fannkuch_redux            ║ 0.066406s  ║ 0.062037s  ║ 1.0704x  ║ C      ║ MATCH     ║
║ mandelbrot                ║ 0.729510s  ║ 0.689749s  ║ 1.0576x  ║ C      ║ MATCH     ║
║ kalman_filter_runtime     ║ 0.481858s  ║ 0.502010s  ║ 0.9598x  ║ Briev  ║ MATCH     ║
║ knucleotide               ║ 0.243628s  ║ 0.202937s  ║ 1.2005x  ║ C      ║ MATCH     ║
║ cancel_math               ║ 0.045843s  ║ 0.070521s  ║ 0.6500x  ║ Briev  ║ MATCH     ║
║ bit_clear                 ║            ║            ║          ║ correctness-only ║ MATCH     ║
║ queue_drain               ║ 0.101063s  ║ 0.072562s  ║ 1.3927x  ║ C      ║ MATCH     ║
║ queue_drain_sym           ║ 0.033954s  ║ 0.047809s  ║ 0.7102x  ║ Briev  ║ MATCH     ║
║ queue_drain_idio          ║ 0.198160s  ║ -          ║ N/A      ║ native ║ PASS      ║
║ stack_push_pop            ║ 0.072670s  ║ 0.067294s  ║ 1.0798x  ║ C      ║ MATCH     ║
║ interval_step             ║ 0.069407s  ║ 0.068452s  ║ 1.0139x  ║ C      ║ MATCH     ║
║ telemetry_stream          ║ 0.149065s  ║ 0.187930s  ║ 0.7931x  ║ Briev  ║ MATCH     ║
║ pid_control               ║ 0.360049s  ║ 0.389631s  ║ 0.9240x  ║ Briev  ║ MATCH     ║
║ matrix_pipeline           ║ 0.306721s  ║ 0.279018s  ║ 1.0992x  ║ C      ║ MATCH     ║
║ accumulator_flush         ║ 0.100240s  ║ 0.136645s  ║ 0.7335x  ║ Briev  ║ MATCH     ║
║ sweep_sparse              ║ 0.184843s  ║ 0.198144s  ║ 0.9328x  ║ Briev  ║ MATCH     ║
║ sweep_mid                 ║ 0.164657s  ║ 0.189856s  ║ 0.8672x  ║ Briev  ║ MATCH     ║
║ sweep_dense               ║ 0.398295s  ║ 0.398771s  ║ 0.9988x  ║ Briev  ║ MATCH     ║
║ sweep_arr                 ║ 0.366172s  ║ 0.380930s  ║ 0.9612x  ║ Briev  ║ MATCH     ║
║ series_converge           ║            ║            ║          ║ correctness-only ║ MATCH     ║
║ global_lifetime           ║ 0.070019s  ║ 0.078996s  ║ 0.8863x  ║ Briev  ║ MATCH     ║
║ deep_recursion            ║            ║            ║          ║ correctness-only ║ MATCH     ║
║ arena_churn               ║ 0.038706s  ║ 0.068465s  ║ 0.5653x  ║ Briev  ║ MATCH     ║
║ linked_list               ║ 1.861179s  ║ 1.833274s  ║ 1.0152x  ║ C      ║ MATCH     ║
║ hash_ops                  ║ 1.054257s  ║ 0.991948s  ║ 1.0628x  ║ C      ║ MATCH     ║
║ hash_ops_idio             ║ 0.750594s  ║ 0.736003s  ║ 1.0198x  ║ C      ║ MATCH     ║
║ enemy_swarm               ║ 0.119889s  ║ 0.122156s  ║ 0.9814x  ║ Briev  ║ MATCH     ║
║ recommender               ║ 0.014168s  ║ 0.014700s  ║ 0.9638x  ║ Briev  ║ MATCH     ║
║ ws_frame                  ║ 0.075789s  ║ 0.071911s  ║ 1.0539x  ║ C      ║ MATCH     ║
║ fsm_dispatch              ║ 0.158705s  ║ 0.250869s  ║ 0.6326x  ║ Briev  ║ MATCH     ║
║ arena_bump                ║ 0.356068s  ║ 0.164078s  ║ 2.1701x  ║ C      ║ MATCH     ║
║ spsc_ring                 ║ 0.182116s  ║ 0.080986s  ║ 2.2487x  ║ C      ║ MATCH     ║
║ bridge_glue               ║            ║            ║          ║ bridge ║ PASS      ║
║ bridge_multi              ║            ║            ║          ║ bridge ║ PASS      ║
```

## 2026-12-27 19:28 CET · Combined LLVM and copy transfer

All 42 benchmark LLVM files and three F8 probes were byte identical to
the baseline. All 44 harness rows completed successfully. These single
samples overlap other builds. No comparative speed conclusion is justified.

```text
║ Benchmark                 ║ Briev      ║ C          ║ Ratio    ║ Winner ║ Correct   ║
║ ring_buffer               ║ 0.066890s  ║ 0.108022s  ║ 0.6192x  ║ Briev  ║ MATCH     ║
║ float_math                ║ 0.049807s  ║ 0.090191s  ║ 0.5522x  ║ Briev  ║ MATCH     ║
║ float_math_nonzero        ║ 0.164544s  ║ 0.178341s  ║ 0.9226x  ║ Briev  ║ MATCH     ║
║ sparse_dispatch           ║ 0.055788s  ║ 0.047501s  ║ 1.1744x  ║ C      ║ MATCH     ║
║ print_loop                ║ 0.028304s  ║ 0.051600s  ║ 0.5485x  ║ Briev  ║ MATCH     ║
║ nbody_newton              ║ 5.078755s  ║ 7.515491s  ║ 0.6757x  ║ Briev  ║ MATCH     ║
║ nbody_newton_accel        ║ 1.061368s  ║ 0.089647s  ║ 11.8394x ║ C      ║ MATCH     ║
║ nbody_sqrt                ║ 2.646258s  ║ 3.328860s  ║ 0.7949x  ║ Briev  ║ MATCH     ║
║ nbody_sqrt_idio           ║ 1.896031s  ║ 2.071534s  ║ 0.9152x  ║ Briev  ║ MATCH     ║
║ fasta                     ║ 0.264999s  ║ 0.289792s  ║ 0.9144x  ║ Briev  ║ MATCH     ║
║ fannkuch_redux            ║ 0.058571s  ║ 0.051415s  ║ 1.1391x  ║ C      ║ MATCH     ║
║ mandelbrot                ║ 0.785913s  ║ 0.652983s  ║ 1.2035x  ║ C      ║ MATCH     ║
║ kalman_filter_runtime     ║ 0.454900s  ║ 0.529896s  ║ 0.8584x  ║ Briev  ║ MATCH     ║
║ knucleotide               ║ 0.244153s  ║ 0.203959s  ║ 1.1970x  ║ C      ║ MATCH     ║
║ cancel_math               ║ 0.054556s  ║ 0.068897s  ║ 0.7918x  ║ Briev  ║ MATCH     ║
║ bit_clear                 ║            ║            ║          ║ correctness-only ║ MATCH     ║
║ queue_drain               ║ 0.101388s  ║ 0.084470s  ║ 1.2002x  ║ C      ║ MATCH     ║
║ queue_drain_sym           ║ 0.034684s  ║ 0.056724s  ║ 0.6114x  ║ Briev  ║ MATCH     ║
║ queue_drain_idio          ║ 0.198757s  ║ -          ║ N/A      ║ native ║ PASS      ║
║ stack_push_pop            ║ 0.063027s  ║ 0.067091s  ║ 0.9394x  ║ Briev  ║ MATCH     ║
║ interval_step             ║ 0.057903s  ║ 0.057787s  ║ 1.0020x  ║ C      ║ MATCH     ║
║ telemetry_stream          ║ 0.147837s  ║ 0.194395s  ║ 0.7604x  ║ Briev  ║ MATCH     ║
║ pid_control               ║ 0.363861s  ║ 0.348663s  ║ 1.0435x  ║ C      ║ MATCH     ║
║ matrix_pipeline           ║ 0.294805s  ║ 0.303836s  ║ 0.9702x  ║ Briev  ║ MATCH     ║
║ accumulator_flush         ║ 0.087195s  ║ 0.137727s  ║ 0.6331x  ║ Briev  ║ MATCH     ║
║ sweep_sparse              ║ 0.205139s  ║ 0.168156s  ║ 1.2199x  ║ C      ║ MATCH     ║
║ sweep_mid                 ║ 0.166692s  ║ 0.189270s  ║ 0.8807x  ║ Briev  ║ MATCH     ║
║ sweep_dense               ║ 0.375346s  ║ 0.394726s  ║ 0.9509x  ║ Briev  ║ MATCH     ║
║ sweep_arr                 ║ 0.407788s  ║ 0.425574s  ║ 0.9582x  ║ Briev  ║ MATCH     ║
║ series_converge           ║            ║            ║          ║ correctness-only ║ MATCH     ║
║ global_lifetime           ║ 0.070690s  ║ 0.080591s  ║ 0.8771x  ║ Briev  ║ MATCH     ║
║ deep_recursion            ║            ║            ║          ║ correctness-only ║ MATCH     ║
║ arena_churn               ║ 0.034293s  ║ 0.057446s  ║ 0.5969x  ║ Briev  ║ MATCH     ║
║ linked_list               ║ 1.905498s  ║ 2.046166s  ║ 0.9312x  ║ Briev  ║ MATCH     ║
║ hash_ops                  ║ 0.790855s  ║ 0.724271s  ║ 1.0919x  ║ C      ║ MATCH     ║
║ hash_ops_idio             ║ 0.708917s  ║ 0.680161s  ║ 1.0422x  ║ C      ║ MATCH     ║
║ enemy_swarm               ║ 0.101836s  ║ 0.141088s  ║ 0.7217x  ║ Briev  ║ MATCH     ║
║ recommender               ║ 0.013751s  ║ 0.013919s  ║ 0.9879x  ║ Briev  ║ MATCH     ║
║ ws_frame                  ║ 0.075196s  ║ 0.072158s  ║ 1.0421x  ║ C      ║ MATCH     ║
║ fsm_dispatch              ║ 0.163878s  ║ 0.164858s  ║ 0.9940x  ║ Briev  ║ MATCH     ║
║ arena_bump                ║ 0.353417s  ║ 0.187283s  ║ 1.8870x  ║ C      ║ MATCH     ║
║ spsc_ring                 ║ 0.184539s  ║ 0.078683s  ║ 2.3453x  ║ C      ║ MATCH     ║
║ bridge_glue               ║            ║            ║          ║ bridge ║ PASS      ║
║ bridge_multi              ║            ║            ║          ║ bridge ║ PASS      ║
```

All 89 retained application inputs matched their checksums. AssemBLOCK
produced HTML SHA-256 `ca23315ad53d7b00b1431858a5abf7f60b5e147898acb58c54204bf90af9bd4f`
under the 24 GiB address-space cap. The default browser executable was
absent. The same four interaction checks passed with the installed Chrome
for Testing 161.0.8219.4. Compared with the prior retained trace, changed
unions remained 43,557,771 and enqueued nodes remained 82,016,059.
The 48,461 fewer union calls are consistent with skipping self-edges.
Unchanged unions still account for 13,396,263,542 of 13,707,950,984
source pages. Delta propagation remains open. Identical counts and HTML
do not establish exact release-plan equivalence for every application.

The explicit copy regression was challenged in an isolated Rust replay
using the actual transfer body. Replacing the first eager union operator
with short-circuit OR dropped constant 7 from the destination, leaving
only 11. The original returned both. Both emission routes passed the
nested binding case. Praetor still reports complexity diagnostics in
five source directories. With identical repository configuration the LLVM
directory went from 575 to 573, the other four counts were unchanged
and tests passed. The conversion helper dropped from seven parameters
to six but exceeds the complexity and length targets. Retain the full
logs outside the repository. No change to release or verification policy.

## 2026-12-27 19:33 CET · Local checks

Quick selected and passed 5,047 tests. The complementary conformance
sweep passed one test and the guarded binding integration passed all 17.
Cargo build passed with the same warning inventory as the clean baseline.
The independent tree oracle and cyclic worklist comparison passed.
The dedicated quick manifest is 20261227T182814Z-2ed92a8b40dd. The full
shared-analysis gate remains required before publication.
