---
schema: "codex-work-plan/v1"
created_at: "2026-12-20T22:51:17+01:00"
timezone: "Europe/Amsterdam"
status: "in_progress"
baseline_commit: "d224b7b449bd611e4359fa37a8a79f0d46159637"
supersedes: []
superseded_by: []
related: []
---

# arena-queue-device

## Purpose

Establish remaining arena ownership costs, queue alias proof and device parity

## Approach and alternatives

Compare reduced controls with emitted IR and independent references. Reject assumptions that fail counterexamples.


## Scope and documentation


## Verification

- Runtime suite, ABI and ownership controls, LLVM and device checks, quick plus conformance and full for shared changes

## Results and evidence


## Change history

- 2026-12-20T22:51:17+01:00 — Plan created before implementation.

Related [prior measurements](2026-12-20-205310-queue-proof-and-rubedo.md).
At d224b7b44, prefer proving absence of allocation to stripping hooks,
derive header/backing separation from allocation identity, and use existing
selection semantics for PTX. Reject speculation across traps or aliasing,
different outputs, or no measurable improvement. Preserve rationale and
update LLVM memory and accelerator architecture notes for landed changes.
Consumer staging belongs in its generator with device/CPU parity checks.

## Baseline d224b7b44, BOUND=1000000, BENCH_REPS=8

```
║ Benchmark                 ║ Briev      ║ C          ║ Ratio    ║ Winner ║ Correct   ║
║ ring_buffer               ║ 0.045291s  ║ 0.046125s  ║ 0.9819x  ║ Briev  ║ MATCH     ║
║ float_math                ║ 0.001180s  ║ 0.001738s  ║ 0.6792x  ║ Briev  ║ MATCH     ║
║ float_math_nonzero        ║ 0.003276s  ║ 0.003184s  ║ 1.0291x  ║ C      ║ MATCH     ║
║ sparse_dispatch           ║ 0.001506s  ║ 0.001207s  ║ 1.2480x  ║ C      ║ MATCH     ║
║ print_loop                ║ 0.000912s  ║ 0.001318s  ║ 0.6919x  ║ Briev  ║ MATCH     ║
║ nbody_newton              ║ 0.085830s  ║ 0.122828s  ║ 0.6988x  ║ Briev  ║ MATCH     ║
║ nbody_newton_accel        ║ 1.274945s  ║ 0.088713s  ║ 14.3716x ║ C      ║ MATCH     ║
║ nbody_sqrt                ║ 0.044510s  ║ 0.060419s  ║ 0.7367x  ║ Briev  ║ MATCH     ║
║ nbody_sqrt_idio           ║ 0.047513s  ║ 0.037461s  ║ 1.2683x  ║ C      ║ MATCH     ║
║ fasta                     ║ 0.004278s  ║ 0.005298s  ║ 0.8075x  ║ Briev  ║ MATCH     ║
║ fannkuch_redux            ║ 0.001171s  ║ 0.001462s  ║ 0.8005x  ║ Briev  ║ MATCH     ║
║ mandelbrot                ║ 0.013542s  ║ 0.012055s  ║ 1.1234x  ║ C      ║ MATCH     ║
║ kalman_filter_runtime     ║ 0.008163s  ║ 0.009045s  ║ 0.9025x  ║ Briev  ║ MATCH     ║
║ knucleotide               ║ 0.003785s  ║ 0.003617s  ║ 1.0466x  ║ C      ║ MATCH     ║
║ cancel_math               ║ 0.001287s  ║ 0.001367s  ║ 0.9418x  ║ Briev  ║ MATCH     ║
║ bit_clear                 ║ 0.000376s  ║ 0.000355s  ║ 1.0584x  ║ C      ║ MATCH     ║
║ queue_drain               ║ 0.000393s  ║ 0.000953s  ║ 0.4126x  ║ Briev  ║ MATCH     ║
║ queue_drain_sym           ║ 0.000874s  ║ 0.000975s  ║ 0.8969x  ║ Briev  ║ MATCH     ║
║ queue_drain_idio          ║ 0.003922s  ║ 0.001192s  ║ 3.2890x  ║ C      ║ MATCH     ║
║ stack_push_pop            ║ 0.000463s  ║ 0.000860s  ║ 0.5387x  ║ Briev  ║ MATCH     ║
║ interval_step             ║ 0.001182s  ║ 0.001232s  ║ 0.9592x  ║ Briev  ║ MATCH     ║
║ telemetry_stream          ║ 0.002732s  ║ 0.002845s  ║ 0.9602x  ║ Briev  ║ MATCH     ║
║ pid_control               ║ 0.007296s  ║ 0.006509s  ║ 1.1209x  ║ C      ║ MATCH     ║
║ matrix_pipeline           ║ 0.005428s  ║ 0.004669s  ║ 1.1624x  ║ C      ║ MATCH     ║
║ accumulator_flush         ║ 0.001635s  ║ 0.002280s  ║ 0.7172x  ║ Briev  ║ MATCH     ║
║ sweep_sparse              ║ 0.003316s  ║ 0.003360s  ║ 0.9869x  ║ Briev  ║ MATCH     ║
║ sweep_mid                 ║ 0.003032s  ║ 0.003085s  ║ 0.9827x  ║ Briev  ║ MATCH     ║
║ sweep_dense               ║ 0.006507s  ║ 0.006120s  ║ 1.0633x  ║ C      ║ MATCH     ║
║ sweep_arr                 ║ 0.006619s  ║ 0.006414s  ║ 1.0320x  ║ C      ║ MATCH     ║
║ series_converge           ║ 0.000215s  ║ 0.000278s  ║ 0.7721x  ║ Briev  ║ MATCH     ║
║ global_lifetime           ║ 0.000382s  ║ 0.000988s  ║ 0.3860x  ║ Briev  ║ MATCH     ║
║ deep_recursion            ║ 0.000345s  ║ 0.000349s  ║ 0.9900x  ║ Briev  ║ MATCH     ║
║ arena_churn               ║ 0.000558s  ║ 0.001530s  ║ 0.3647x  ║ Briev  ║ MATCH     ║
║ linked_list               ║ 0.019079s  ║ 0.034713s  ║ 0.5496x  ║ Briev  ║ MATCH     ║
║ hash_ops                  ║ 0.026335s  ║ 0.027317s  ║ 0.9641x  ║ Briev  ║ MATCH     ║
║ hash_ops_idio             ║ 0.040024s  ║ 0.015174s  ║ 2.6377x  ║ C      ║ MATCH     ║
║ enemy_swarm               ║ 0.002240s  ║ 0.002319s  ║ 0.9657x  ║ Briev  ║ MATCH     ║
║ recommender               ║ 0.011152s  ║ 0.011197s  ║ 0.9960x  ║ Briev  ║ MATCH     ║
║ ws_frame                  ║ 0.013206s  ║ 0.010941s  ║ 1.2070x  ║ C      ║ MATCH     ║
║ fsm_dispatch              ║ 0.003217s  ║ 0.003628s  ║ 0.8868x  ║ Briev  ║ MATCH     ║
║ arena_bump                ║ 0.007371s  ║ 0.001147s  ║ 6.4267x  ║ C      ║ MATCH     ║
║ spsc_ring                 ║ 0.003450s  ║ 0.001227s  ║ 2.8114x  ║ C      ║ MATCH     ║
║ bridge_glue               ║ done       ║            ║          ║        ║ MATCH     ║
║ bridge_multi              ║ done       ║            ║          ║        ║ PASS      ║
```

## 23:05 CET evidence and decisions

DeepSeek Flash proposed PTX branching and the nested test. Integration
uses the shared predicate allocator and checks literal width. The original
explicit PTX build stopped on the first integer match. A real projection
now assembles for sm_86 and returns 10240 bit-identical FP32 partials
through CUDA. Test the oversized pattern rejection separately. The
[accelerator inventory](../architecture/accelerator-hir-inventory.md)
records the boundary. Run cargo build, quick, complementary conformance,
Praetor and the full suite. Logs live under /tmp/briev-leg.Y8pw9fwi.

DeepSeek's collection review found no basis for a blanket header/payload
alias promise. On actual queue IR a noalias return on the region wrapper
removed the linked length increment. The standard LTO link, stdout checks
at 5, 16385, 5000001 and 50000001, then nine rotating user CPU runs at
50000001 gave 0.178760 s baseline, 0.073375 s experiment and 0.046117 s C.
Do not ship that assumption. The wrapper records the pointer in the region
list. The review could not establish the necessary alias guarantee across
all callers. Marking the underlying malloc alone, inlining the wrapper or
returning the original address after successful adoption all retained the
linked increment. No queue timing claim applies to production.

The arena reduction falsified the pointer cast hypothesis. Keeping casts
and removing both reset and print removes the iteration frame. Either
call alone restores it. A reset with no declared output may still be
classified as returning an image. Absence of an arrow alone cannot rule
out an inferred value. Print roots the full helper family for liveness,
including allocating conversions. Model actual effects separately before
narrowing either path. Retain the conservative frame in this build.

## 23:19 CET release measurements

The release compiler ran the same 44 workloads from the isolated baseline
tree. Every output check passed. The PTX change is independent of CPU
code generation. These single-suite results do not establish a speedup.
Both CUDA and Vulkan reported the selected driver and produced all 10,240
reference partials bit for bit. A further control compiled a literal
4294967296 as a match input, which the u32 emitter would truncate to zero.
DeepSeek proposed checking both constant operands. The table predates
this diagnostic-only follow-up.

### After PTX selection, BOUND=1000000, BENCH_REPS=8

```
║ Benchmark                 ║ Briev      ║ C          ║ Ratio    ║ Winner ║ Correct   ║
║ ring_buffer               ║ 0.046492s  ║ 0.045624s  ║ 1.0190x  ║ C      ║ MATCH     ║
║ float_math                ║ 0.000997s  ║ 0.001251s  ║ 0.7976x  ║ Briev  ║ MATCH     ║
║ float_math_nonzero        ║ 0.003402s  ║ 0.003502s  ║ 0.9714x  ║ Briev  ║ MATCH     ║
║ sparse_dispatch           ║ 0.000912s  ║ 0.001195s  ║ 0.7637x  ║ Briev  ║ MATCH     ║
║ print_loop                ║ 0.000630s  ║ 0.000941s  ║ 0.6693x  ║ Briev  ║ MATCH     ║
║ nbody_newton              ║ 0.084648s  ║ 0.121810s  ║ 0.6949x  ║ Briev  ║ MATCH     ║
║ nbody_newton_accel        ║ 1.243037s  ║ 0.106150s  ║ 11.7101x ║ C      ║ MATCH     ║
║ nbody_sqrt                ║ 0.042951s  ║ 0.058183s  ║ 0.7382x  ║ Briev  ║ MATCH     ║
║ nbody_sqrt_idio           ║ 0.045195s  ║ 0.042235s  ║ 1.0701x  ║ C      ║ MATCH     ║
║ fasta                     ║ 0.004358s  ║ 0.005407s  ║ 0.8059x  ║ Briev  ║ MATCH     ║
║ fannkuch_redux            ║ 0.001010s  ║ 0.001108s  ║ 0.9110x  ║ Briev  ║ MATCH     ║
║ mandelbrot                ║ 0.013457s  ║ 0.013076s  ║ 1.0291x  ║ C      ║ MATCH     ║
║ kalman_filter_runtime     ║ 0.008507s  ║ 0.009159s  ║ 0.9288x  ║ Briev  ║ MATCH     ║
║ knucleotide               ║ 0.004053s  ║ 0.003899s  ║ 1.0394x  ║ C      ║ MATCH     ║
║ cancel_math               ║ 0.001134s  ║ 0.001263s  ║ 0.8984x  ║ Briev  ║ MATCH     ║
║ bit_clear                 ║ 0.000379s  ║ 0.000288s  ║ 1.3157x  ║ C      ║ MATCH     ║
║ queue_drain               ║ 0.000823s  ║ 0.001282s  ║ 0.6419x  ║ Briev  ║ MATCH     ║
║ queue_drain_sym           ║ 0.000512s  ║ 0.001038s  ║ 0.4936x  ║ Briev  ║ MATCH     ║
║ queue_drain_idio          ║ 0.003564s  ║ 0.001119s  ║ 3.1837x  ║ C      ║ MATCH     ║
║ stack_push_pop            ║ 0.000345s  ║ 0.001132s  ║ 0.3043x  ║ Briev  ║ MATCH     ║
║ interval_step             ║ 0.001327s  ║ 0.001468s  ║ 0.9038x  ║ Briev  ║ MATCH     ║
║ telemetry_stream          ║ 0.002818s  ║ 0.003161s  ║ 0.8916x  ║ Briev  ║ MATCH     ║
║ pid_control               ║ 0.006558s  ║ 0.006168s  ║ 1.0633x  ║ C      ║ MATCH     ║
║ matrix_pipeline           ║ 0.005686s  ║ 0.004920s  ║ 1.1557x  ║ C      ║ MATCH     ║
║ accumulator_flush         ║ 0.002402s  ║ 0.002691s  ║ 0.8926x  ║ Briev  ║ MATCH     ║
║ sweep_sparse              ║ 0.003458s  ║ 0.002943s  ║ 1.1748x  ║ C      ║ MATCH     ║
║ sweep_mid                 ║ 0.003131s  ║ 0.003103s  ║ 1.0089x  ║ C      ║ MATCH     ║
║ sweep_dense               ║ 0.006607s  ║ 0.006457s  ║ 1.0232x  ║ C      ║ MATCH     ║
║ sweep_arr                 ║ 0.006302s  ║ 0.006555s  ║ 0.9613x  ║ Briev  ║ MATCH     ║
║ series_converge           ║ 0.000223s  ║ 0.000552s  ║ 0.4035x  ║ Briev  ║ MATCH     ║
║ global_lifetime           ║ 0.000540s  ║ 0.001326s  ║ 0.4073x  ║ Briev  ║ MATCH     ║
║ deep_recursion            ║ 0.000357s  ║ 0.000364s  ║ 0.9794x  ║ Briev  ║ MATCH     ║
║ arena_churn               ║ 0.000700s  ║ 0.001624s  ║ 0.4313x  ║ Briev  ║ MATCH     ║
║ linked_list               ║ 0.020008s  ║ 0.033658s  ║ 0.5945x  ║ Briev  ║ MATCH     ║
║ hash_ops                  ║ 0.021874s  ║ 0.020083s  ║ 1.0892x  ║ C      ║ MATCH     ║
║ hash_ops_idio             ║ 0.037791s  ║ 0.013863s  ║ 2.7260x  ║ C      ║ MATCH     ║
║ enemy_swarm               ║ 0.002380s  ║ 0.002338s  ║ 1.0181x  ║ C      ║ MATCH     ║
║ recommender               ║ 0.010814s  ║ 0.011186s  ║ 0.9668x  ║ Briev  ║ MATCH     ║
║ ws_frame                  ║ 0.012772s  ║ 0.010253s  ║ 1.2457x  ║ C      ║ MATCH     ║
║ fsm_dispatch              ║ 0.002996s  ║ 0.003552s  ║ 0.8436x  ║ Briev  ║ MATCH     ║
║ arena_bump                ║ 0.007565s  ║ 0.001106s  ║ 6.8419x  ║ C      ║ MATCH     ║
║ spsc_ring                 ║ 0.003388s  ║ 0.001467s  ║ 2.3088x  ║ C      ║ MATCH     ║
║ bridge_glue               ║ done       ║            ║          ║        ║ MATCH     ║
║ bridge_multi              ║ done       ║            ║          ║        ║ PASS      ║
```
