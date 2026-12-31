# Isolate global initializer ownership cost

Created 2026-12-31T14:22:37+01:00 Europe/Amsterdam. Related [previous profile](2026-12-31-121319-checked-constants-methods-policies.md).

At fb02f5f7a the application and client spent 21.9 and 11.9 seconds in ownership.
Split indexing, eligibility, expansion, solving and diagnostic work on pinned
Codebender de20a8687bdf979c533e05f7238f3d354fc62aae. Compare identical
release inputs, flags, diagnostics and reclaimable results. Reject changes
if phase cost fails to explain wall time, results differ or savings disappear.
Prefer eliminating proven redundant work to cross-revision caching. Preserve
foreign borrowing, consuming and unknown diagnostics and declaration order.
Run clean release runtime suite before and after, compare emitted IR and
observable output, focused ownership controls, quick, conformance, build,
Praetor and full. Preserve rationale comments and update reclamation architecture
and roadmap for measured results. No change to language semantics.
Review post-rewrite HIR and policy composition independently for compatible
increments. No stale evidence or unapproved policy constructors.
Evidence directory is briev-init-1430 under the local cache.

## 14:29 CET · Attribution and trial

The instrumented release measured client/application indexing 10/12 ms, graph
construction 30/37 ms and propagation 13.46/29.85 s under competing load.
A separate gprofng client sample placed 84% inclusive in contents_since.
These are attribution probes only. Graph clone removal cannot account for this.
The first three DeepSeek Flash briefs reviewed ownership, policy and HIR.
A fourth ran out of output. Test one solve-local snapshot per growing read.
Old roots can be skipped only when untouched since this edge last read them.
New roots must deliver old contents. A growing copy destination needs a full
read. Compare the original solver on the identical graph and check actual
generated IR. Reject the experiment on disagreement or no measured gain.

## 14:30 CET · Qualification geometry

The default runtime script budgets about two hours per arm. Use its
BENCH_REPS=1 QUICK=1 BOUND=1000000 settings on both clean-source arms for
coverage only. Preserve harness-specific bounds. Compare generated LLVM
at the same geometry. No runtime speed claim from single samples.

## 14:32 CET · Rejected geometry

One million iterations failed nonempty output checks. The applications print
at five million. Repeat at BOUND=5000000 with QUICK=1 BENCH_REPS=1 for
both arms. Preserve the failed log and original correctness requirements.

## Clean control, 44 rows

~~~
║ Benchmark                 ║ Briev      ║ C          ║ Ratio    ║ Winner ║ Correct   ║
║ ring_buffer               ║ 0.009990s  ║ 0.009138s  ║ 1.0932x  ║ C      ║ MATCH     ║
║ float_math                ║ 0.007789s  ║ 0.010566s  ║ 0.7371x  ║ Briev  ║ MATCH     ║
║ float_math_nonzero        ║ 0.020563s  ║ 0.023242s  ║ 0.8847x  ║ Briev  ║ MATCH     ║
║ sparse_dispatch           ║ 0.007322s  ║ 0.007079s  ║ 1.0343x  ║ C      ║ MATCH     ║
║ print_loop                ║ 0.004885s  ║ 0.008249s  ║ 0.5921x  ║ Briev  ║ MATCH     ║
║ nbody_newton              ║ 0.483003s  ║ 0.724641s  ║ 0.6665x  ║ Briev  ║ MATCH     ║
║ nbody_newton_accel        ║ 0.877780s  ║ 0.123293s  ║ 7.1194x  ║ C      ║ MATCH     ║
║ nbody_sqrt                ║ 0.243047s  ║ 0.343280s  ║ 0.7080x  ║ Briev  ║ MATCH     ║
║ nbody_sqrt_idio           ║ 0.215153s  ║ 0.208436s  ║ 1.0322x  ║ C      ║ MATCH     ║
║ fasta                     ║ 0.027511s  ║ 0.035485s  ║ 0.7752x  ║ Briev  ║ MATCH     ║
║ fannkuch_redux            ║ 0.007787s  ║ 0.007329s  ║ 1.0624x  ║ C      ║ MATCH     ║
║ mandelbrot                ║ 0.086948s  ║ 0.077328s  ║ 1.1244x  ║ C      ║ MATCH     ║
║ kalman_filter_runtime     ║ 0.055596s  ║ 0.058286s  ║ 0.9538x  ║ Briev  ║ MATCH     ║
║ knucleotide               ║ 0.025718s  ║ 0.026373s  ║ 0.9751x  ║ Briev  ║ MATCH     ║
║ cancel_math               ║ 0.007153s  ║ 0.007136s  ║ 1.0023x  ║ C      ║ MATCH     ║
║ bit_clear                 ║            ║            ║          ║ correctness-only ║ MATCH     ║
║ queue_drain               ║ 0.009925s  ║ 0.007984s  ║ 1.2431x  ║ C      ║ MATCH     ║
║ queue_drain_sym           ║ 0.004370s  ║ 0.006649s  ║ 0.6572x  ║ Briev  ║ MATCH     ║
║ queue_drain_idio          ║ 0.024785s  ║ -          ║ N/A      ║ native ║ PASS      ║
║ stack_push_pop            ║ 0.007863s  ║ 0.007840s  ║ 1.0029x  ║ C      ║ MATCH     ║
║ interval_step             ║ 0.007811s  ║ 0.007791s  ║ 1.0025x  ║ C      ║ MATCH     ║
║ telemetry_stream          ║ 0.019487s  ║ 0.019444s  ║ 1.0022x  ║ C      ║ MATCH     ║
║ pid_control               ║ 0.043583s  ║ 0.046307s  ║ 0.9411x  ║ Briev  ║ MATCH     ║
║ matrix_pipeline           ║ 0.032825s  ║ 0.031518s  ║ 1.0414x  ║ C      ║ MATCH     ║
║ accumulator_flush         ║ 0.012553s  ║ 0.015896s  ║ 0.7896x  ║ Briev  ║ MATCH     ║
║ sweep_sparse              ║ 0.031536s  ║ 0.022806s  ║ 1.3827x  ║ C      ║ MATCH     ║
║ sweep_mid                 ║ 0.020489s  ║ 0.020908s  ║ 0.9799x  ║ Briev  ║ MATCH     ║
║ sweep_dense               ║ 0.042751s  ║ 0.045359s  ║ 0.9425x  ║ Briev  ║ MATCH     ║
║ sweep_arr                 ║ 0.043009s  ║ 0.042235s  ║ 1.0183x  ║ C      ║ MATCH     ║
║ series_converge           ║            ║            ║          ║ correctness-only ║ MATCH     ║
║ global_lifetime           ║ 0.008636s  ║ 0.008102s  ║ 1.0659x  ║ C      ║ MATCH     ║
║ deep_recursion            ║            ║            ║          ║ correctness-only ║ MATCH     ║
║ arena_churn               ║ 0.005453s  ║ 0.007229s  ║ 0.7543x  ║ Briev  ║ MATCH     ║
║ linked_list               ║ 0.217262s  ║ 0.203935s  ║ 1.0653x  ║ C      ║ MATCH     ║
║ hash_ops                  ║ 0.128512s  ║ 0.103229s  ║ 1.2449x  ║ C      ║ MATCH     ║
║ hash_ops_idio             ║ 0.106807s  ║ 0.080415s  ║ 1.3281x  ║ C      ║ MATCH     ║
║ enemy_swarm               ║ 0.013060s  ║ 0.014054s  ║ 0.9292x  ║ Briev  ║ MATCH     ║
║ recommender               ║ 0.014393s  ║ 0.015939s  ║ 0.9030x  ║ Briev  ║ MATCH     ║
║ ws_frame                  ║ 0.072568s  ║ 0.070250s  ║ 1.0329x  ║ C      ║ MATCH     ║
║ fsm_dispatch              ║ 0.020647s  ║ 0.021834s  ║ 0.9456x  ║ Briev  ║ MATCH     ║
║ arena_bump                ║ 0.043643s  ║ 0.020962s  ║ 2.0820x  ║ C      ║ MATCH     ║
║ spsc_ring                 ║ 0.025020s  ║ 0.012000s  ║ 2.0850x  ║ C      ║ MATCH     ║
║ bridge_glue               ║            ║            ║          ║ bridge ║ PASS      ║
║ bridge_multi              ║            ║            ║          ║ bridge ║ UNAVAILABLE ║
~~~

## 14:34 CET · Reject alias snapshots

The client visited 1,672,355,446 vs 1,672,364,700 pages and the application
3,084,290,688 vs 3,085,264,438. Equal points, constants, inexact facts,
escapes and memory for 21,674 and 27,150 nodes respectively. The application
trial was slower (25.33 vs 23.96 seconds). Drop the snapshot machinery.
Instead test accumulating many sparse inputs into a dense scratch buffer
only for the duration of a read. No destination popcounts or page searches
until the final union. Bound the scratch by real graph size and preserve
the generic fallback. Compare both exact read results and solver outcomes.

## 14:39 CET · HIR and policy controls

The typechecker and checked pointer targets strip the trailing hash for
declared members before intrinsic fallback. Reproduce the final HIR mismatch
with an object declaring Count returning Bool. Resolve against the current
owner and verify after edits, preserving intrinsic fallback on a miss.
Do not infer overload identities from arity. Test inherited plus local
requirements for idempotent composition and full cleanup. Do not introduce
a new policy value or a cross-revision cache.

14:40 CET. GNU time is unavailable. Use Python monotonic wall time and
wait4 child CPU and peak RSS for paired checks, independently of harness timing.

## 14:43 CET · Measured A/B and disproof

The disposable probe compared every eligible bulk read to the sparse read
on both roots and asserted equality. Both proved reclaimable with no errors.
The implementation shares the selector across HIR and AST, with a scratch
page budget bounded by fan-in and a full sparse retry for outlying payloads
as recommended by a fourth completed DeepSeek review. The opt-in report
counts bulk input pages separately. The isolated mutation replacing OR by
assignment lost node 255 (three instead of four outputs). All seven isolated
tests passed with OR restored. The ordered foreign controls used two calls
in reverse name order. Borrow and consume both checked. Unannotated
parameters failed with both diagnostics byte-identical across arms.

Release check of each pinned root used the same lib tree contents, with
BRIEV_HOME pointing at each archive and --stdlib-path pointing at its lib.
The ownership-only candidate vs control was measured in ABBA order before
the HIR and policy changes and the equivalent fixed-array OR refactor.
Wall seconds, user seconds and peak RSS in KiB follow. Concurrent builds
and only two trials per arm make these indicative, not a guarantee.

~~~
base client 18.146 17.813127 392020
base codebender 32.617 32.0349 507536
profile client 13.87 13.568866 393092
profile codebender 27.035 26.637557 505772
profile client 15.041 14.726245 392800
profile codebender 21.876 21.550442 505284
base client 16.051 15.810858 391904
base codebender 31.411 31.027748 506936
~~~

Mean wall time fell from 17.10 to 14.46 seconds on client and from 32.01
to 24.46 on codebender. All eight checks succeeded. The ownership-only
runtime run produced byte-identical LLVM for all 42 root benchmark modules.
The optional Node koffi bridge was unavailable on both arms.

At fb02f5f7a a standalone library probe of lower_checked_typed produced
Int for b.Count#() despite the declared Boolean Count. Test the actual
annotation and force verifier rejection by renaming the declaration.
The HIR review proposed stable revision keys, but reuse without complete
dependencies would risk stale evidence. Keep current-revision lookup.
Use the policy review's idempotence control without a redundant settings
wrapper. A local marker and inherited strict path now combine once.

## Combined release, 44 rows

~~~
║ Benchmark                 ║ Briev      ║ C          ║ Ratio    ║ Winner ║ Correct   ║
║ ring_buffer               ║ 0.010187s  ║ 0.009432s  ║ 1.0800x  ║ C      ║ MATCH     ║
║ float_math                ║ 0.007542s  ║ 0.011258s  ║ 0.6699x  ║ Briev  ║ MATCH     ║
║ float_math_nonzero        ║ 0.020176s  ║ 0.022799s  ║ 0.8849x  ║ Briev  ║ MATCH     ║
║ sparse_dispatch           ║ 0.007519s  ║ 0.006527s  ║ 1.1519x  ║ C      ║ MATCH     ║
║ print_loop                ║ 0.003790s  ║ 0.007670s  ║ 0.4941x  ║ Briev  ║ MATCH     ║
║ nbody_newton              ║ 0.492917s  ║ 0.725089s  ║ 0.6798x  ║ Briev  ║ MATCH     ║
║ nbody_newton_accel        ║ 0.935629s  ║ 0.136275s  ║ 6.8657x  ║ C      ║ MATCH     ║
║ nbody_sqrt                ║ 0.256071s  ║ 0.354240s  ║ 0.7228x  ║ Briev  ║ MATCH     ║
║ nbody_sqrt_idio           ║ 0.223152s  ║ 0.193156s  ║ 1.1552x  ║ C      ║ MATCH     ║
║ fasta                     ║ 0.028945s  ║ 0.032961s  ║ 0.8781x  ║ Briev  ║ MATCH     ║
║ fannkuch_redux            ║ 0.008182s  ║ 0.006840s  ║ 1.1961x  ║ C      ║ MATCH     ║
║ mandelbrot                ║ 0.072154s  ║ 0.078119s  ║ 0.9236x  ║ Briev  ║ MATCH     ║
║ kalman_filter_runtime     ║ 0.055074s  ║ 0.059402s  ║ 0.9271x  ║ Briev  ║ MATCH     ║
║ knucleotide               ║ 0.021578s  ║ 0.025910s  ║ 0.8328x  ║ Briev  ║ MATCH     ║
║ cancel_math               ║ 0.006148s  ║ 0.007975s  ║ 0.7709x  ║ Briev  ║ MATCH     ║
║ bit_clear                 ║            ║            ║          ║ correctness-only ║ MATCH     ║
║ queue_drain               ║ 0.010645s  ║ 0.009034s  ║ 1.1783x  ║ C      ║ MATCH     ║
║ queue_drain_sym           ║ 0.003656s  ║ 0.007276s  ║ 0.5024x  ║ Briev  ║ MATCH     ║
║ queue_drain_idio          ║ 0.024293s  ║ -          ║ N/A      ║ native ║ PASS      ║
║ stack_push_pop            ║ 0.008252s  ║ 0.006955s  ║ 1.1864x  ║ C      ║ MATCH     ║
║ interval_step             ║ 0.008772s  ║ 0.007725s  ║ 1.1355x  ║ C      ║ MATCH     ║
║ telemetry_stream          ║ 0.018879s  ║ 0.020391s  ║ 0.9258x  ║ Briev  ║ MATCH     ║
║ pid_control               ║ 0.045055s  ║ 0.042051s  ║ 1.0714x  ║ C      ║ MATCH     ║
║ matrix_pipeline           ║ 0.034337s  ║ 0.032350s  ║ 1.0614x  ║ C      ║ MATCH     ║
║ accumulator_flush         ║ 0.011748s  ║ 0.017572s  ║ 0.6685x  ║ Briev  ║ MATCH     ║
║ sweep_sparse              ║ 0.022180s  ║ 0.020140s  ║ 1.1012x  ║ C      ║ MATCH     ║
║ sweep_mid                 ║ 0.020539s  ║ 0.020280s  ║ 1.0127x  ║ C      ║ MATCH     ║
║ sweep_dense               ║ 0.042471s  ║ 0.046081s  ║ 0.9216x  ║ Briev  ║ MATCH     ║
║ sweep_arr                 ║ 0.040911s  ║ 0.040726s  ║ 1.0045x  ║ C      ║ MATCH     ║
║ series_converge           ║            ║            ║          ║ correctness-only ║ MATCH     ║
║ global_lifetime           ║ 0.007807s  ║ 0.008518s  ║ 0.9165x  ║ Briev  ║ MATCH     ║
║ deep_recursion            ║            ║            ║          ║ correctness-only ║ MATCH     ║
║ arena_churn               ║ 0.005615s  ║ 0.008235s  ║ 0.6818x  ║ Briev  ║ MATCH     ║
║ linked_list               ║ 0.209069s  ║ 0.192961s  ║ 1.0834x  ║ C      ║ MATCH     ║
║ hash_ops                  ║ 0.121692s  ║ 0.112101s  ║ 1.0855x  ║ C      ║ MATCH     ║
║ hash_ops_idio             ║ 0.092065s  ║ 0.068778s  ║ 1.3385x  ║ C      ║ MATCH     ║
║ enemy_swarm               ║ 0.013228s  ║ 0.015873s  ║ 0.8333x  ║ Briev  ║ MATCH     ║
║ recommender               ║ 0.020960s  ║ 0.014095s  ║ 1.4870x  ║ C      ║ MATCH     ║
║ ws_frame                  ║ 0.071074s  ║ 0.068267s  ║ 1.0411x  ║ C      ║ MATCH     ║
║ fsm_dispatch              ║ 0.019867s  ║ 0.020260s  ║ 0.9806x  ║ Briev  ║ MATCH     ║
║ arena_bump                ║ 0.044010s  ║ 0.018364s  ║ 2.3965x  ║ C      ║ MATCH     ║
║ spsc_ring                 ║ 0.019211s  ║ 0.009672s  ║ 1.9862x  ║ C      ║ MATCH     ║
║ bridge_glue               ║            ║            ║          ║ bridge ║ PASS      ║
║ bridge_multi              ║            ║            ║          ║ bridge ║ UNAVAILABLE ║
~~~

All 42 runtime LLVM modules matched the control byte for byte. Both
large roots and all three foreign controls passed again. The combined
build includes the fixed-array OR, HIR change and policy deduplication.
The unavailable bridge still needs optional Node koffi. The unrelated
[Java issue](https://github.com/Randozart/briev-lang/issues/342) is open.
This host lacks javac. Do not count the Java self-skip as JNI qualification.
Final gate logs and source hashes remain outside the repository in the
evidence directory named above. Kani was not run.
