# Alias lifetimes, helper writes and clean grouped-read qualification

Created 2027-01-01T23:09:40+01:00 Europe/Amsterdam at 93763d877. Follows
[aggregate effects](2027-01-01-210407-disjoint-aggregate-effects.md).

Use checked local identities and last use to release conservative
replacement restrictions on dead copies. Require every admitted helper
write to preserve the measured property on all paths. Decline uncertain
indices, active copies, cycles, escapes and unknown writers. Replaying a
call or inferring semantics from its name would create false proofs.

For the compiler cost experiment, build separate stock and grouped
release compilers. Compare both archived roots and small inputs, fresh
processes, alternating order, CPU affinity, peak memory and reference
answers. Reject adoption if gains do not repeat on both roots or if
correctness, small inputs or memory regress. Validate cache invalidation,
epochs, bypass and exact identity reuse. No emitted runtime optimization.
Retain existing rationale and update verifier architecture and roadmap.

Record controls, build warnings, diagnostics and offline link results,
focused CLI and library tests, quick, complementary conformance and full
gates in ~/.cache/briev-lifetime-2309 on an isolated matching index.

## 23:16 CET · Verification evidence

Six DeepSeek Flash briefs supplied lifetime and helper proposals,
adversarial controls, cache review and a second implementation audit.
The original nine probes all skipped in red.json. The expanded fixture
in third.json has five independent proofs, three concrete violations and
seven unresolved obligations. A later third copy in a loop or a later
use in a bound still blocks replacement. A previously valid second
slot becomes invalid after replacing a pair by a singleton. The same
helper is checked against each actual argument. A negative slot or one
invalid write in an otherwise valid sequence refuses the projection.

The five positive examples ran separately without their postconditions
using the reference interpreter and optimized LLVM. Both returned
3, 1, 2, 2 and 1 in fixture order (parity.log). A reviewer raised
watchdog handling. These private projections check normal return and
leave the declaration contract intact. They do not prove watchdog
behavior. Helpers with watchdogs remain ineligible.

Final checks use cargo build, the analysis::verify_bodies library filter,
briev-verify, the verify_report integration suite, offline link and
Praetor deltas, bash scripts/gate.sh quick, the complementary nextest
conformance_sweep and bash scripts/gate.sh full. No device change.

## 23:30 CET · Optional bridge dependency

The disposable stock build lacked the optional Node koffi dependency.
Preserve the original matrix status. Use the cached pinned 3.5.1
package privately and repeat the missing bridge checks for both
binaries. No change to repository dependencies.

## 23:42 CET · Clean release qualification

Two separate clean clones of 93763d877 used cargo build --release.
The candidate changed only the grouped raw visit shortcut. The
instrumented experiment from the preceding plan already checked both
modes against contents_since on all 32,298 reads. This qualification
compared separate uninstrumented binaries. All 42 emitted benchmark
LLVM modules matched byte for byte. The stock matrix lacked optional
koffi. Its separate pinned Node rerun returned seven by all three
routes. The grouped matrix included that dependency and passed all
44 rows. See base.matrix, trial.matrix, bridge-base and binaries.

In a disposable copy, deliberately grouping uncached slots by letting
two missing IDs compare equal dropped both raw values. The control got
one member instead of three. Restoring the known-ID check passed all
11 ownership identity tests including interleaved field, epoch, reset,
raw invalidation, reuse and bypass controls. See red-group, green-group,
prodtest and candidate.diff. The experimental test is retained with
the experiment outside the production tree.

Input hashes for all 39 archived files matched the preceding study.
Run separate processes pinned to CPU 3, require exit zero and exactly OK.
Use the corresponding release tree as BRIEV_HOME and supply its standard
library to check. Each root has one warm pair followed by alternating
arm order. Collect monotonic wall time and peak resident KiB with wait4.
The small input is one increment function. Initial medians over twelve
small and six application pairs, in seconds and KiB, follow.

| Input | Stock wall | Grouped wall | Stock RSS | Grouped RSS |
|---|---:|---:|---:|---:|
| Small | 0.04960 | 0.04968 | 30,428 | 30,792 |
| Client | 4.359 | 4.319 | 398,978 | 395,410 |
| Application | 8.247 | 8.511 | 513,326 | 509,902 |

The client improved by 0.9% while application median time rose by
3.2%. Shared host load varied. Run a second series with reversed
starting order and record user plus system CPU as well. Keep both
series and do not discard slow pairs.

## 23:47 CET · Reversed order and decision

Repeat with 24 small pairs and ten pairs per root. Each cell gives
stock / grouped medians. CPU includes user and system time. Median
major faults were zero throughout.

| Input | Wall seconds | CPU seconds | Peak KiB |
|---|---:|---:|---:|
| Small | 0.053231 / 0.053215 | 0.052301 / 0.052127 | 29,760 / 25,526 |
| Client | 4.091071 / 4.066540 | 4.068096 / 4.045600 | 398,726 / 395,022 |
| Application | 6.423965 / 6.351475 | 6.390060 / 6.318661 | 512,624 / 509,674 |

Wall time fell 0.6% on the client and 1.1% on the application.
The application changed direction between series, so the improvement
failed the repeatability criterion. Leave production reads unchanged.
Revisit on an idle host if profiling still favors grouping. Raw pair
records are in results and repeated in the evidence directory.

## Runtime controls for the compiler experiment

Separate release builds of 93763d877, stock and with only the grouped
raw visit change. Five repetitions per timed row using the runtime
harness. Values are mean user CPU seconds. Ratios divide Briev by C.
The runs were sequential on a shared machine and establish coverage
only. Do not infer changes to emitted program speed from this table.

| Program | Stock Briev | Stock C | Ratio | Status | Grouped Briev | Grouped C | Ratio | Status |
|---|---:|---:|---:|---|---:|---:|---:|---|
| ring_buffer | 0.076427s | 0.082402s | 0.9274x | MATCH | 0.076309s | 0.076085s | 1.0029x | MATCH |
| float_math | 0.052150s | 0.090292s | 0.5775x | MATCH | 0.056053s | 0.093724s | 0.5980x | MATCH |
| float_math_nonzero | 0.185526s | 0.201181s | 0.9221x | MATCH | 0.178395s | 0.194756s | 0.9159x | MATCH |
| sparse_dispatch | 0.062997s | 0.056734s | 1.1103x | MATCH | 0.063026s | 0.055179s | 1.1422x | MATCH |
| print_loop | 0.029927s | 0.059646s | 0.5017x | MATCH | 0.033007s | 0.056909s | 0.5799x | MATCH |
| nbody_newton | 5.031050s | 7.561684s | 0.6653x | MATCH | 4.961069s | 7.467074s | 0.6643x | MATCH |
| nbody_newton_accel | 0.915233s | 0.117987s | 7.7570x | MATCH | 0.951655s | 0.106289s | 8.9534x | MATCH |
| nbody_sqrt | 2.580247s | 3.384270s | 0.7624x | MATCH | 2.469552s | 3.367825s | 0.7332x | MATCH |
| nbody_sqrt_idio | 1.969941s | 2.128520s | 0.9254x | MATCH | 1.969092s | 2.138815s | 0.9206x | MATCH |
| fasta | 0.233402s | 0.309673s | 0.7537x | MATCH | 0.228039s | 0.302956s | 0.7527x | MATCH |
| fannkuch_redux | 0.059270s | 0.060851s | 0.9740x | MATCH | 0.064061s | 0.060074s | 1.0663x | MATCH |
| mandelbrot | 0.734954s | 0.670956s | 1.0953x | MATCH | 0.734097s | 0.661794s | 1.1092x | MATCH |
| kalman_filter_runtime | 0.473539s | 0.498779s | 0.9493x | MATCH | 0.469861s | 0.507716s | 0.9254x | MATCH |
| knucleotide | 0.223839s | 0.209137s | 1.0702x | MATCH | 0.224763s | 0.214858s | 1.0461x | MATCH |
| cancel_math | 0.046666s | 0.060281s | 0.7741x | MATCH | 0.051052s | 0.062604s | 0.8154x | MATCH |
| bit_clear | – | – | – | MATCH | – | – | – | MATCH |
| queue_drain | 0.090199s | 0.078727s | 1.1457x | MATCH | 0.088481s | 0.073371s | 1.2059x | MATCH |
| queue_drain_sym | 0.029722s | 0.050888s | 0.5840x | MATCH | 0.028772s | 0.056871s | 0.5059x | MATCH |
| queue_drain_idio | 0.214397s | - | N/A | PASS | 0.199018s | - | N/A | PASS |
| stack_push_pop | 0.064759s | 0.062696s | 1.0328x | MATCH | 0.072109s | 0.067178s | 1.0734x | MATCH |
| interval_step | 0.063323s | 0.061324s | 1.0325x | MATCH | 0.067551s | 0.061416s | 1.0998x | MATCH |
| telemetry_stream | 0.155238s | 0.168731s | 0.9200x | MATCH | 0.149341s | 0.176351s | 0.8468x | MATCH |
| pid_control | 0.366580s | 0.359199s | 1.0205x | MATCH | 0.359777s | 0.350082s | 1.0276x | MATCH |
| matrix_pipeline | 0.311219s | 0.283613s | 1.0973x | MATCH | 0.296989s | 0.277706s | 1.0694x | MATCH |
| accumulator_flush | 0.091258s | 0.144875s | 0.6299x | MATCH | 0.094763s | 0.150418s | 0.6299x | MATCH |
| sweep_sparse | 0.185117s | 0.182479s | 1.0144x | MATCH | 0.184867s | 0.176137s | 1.0495x | MATCH |
| sweep_mid | 0.169998s | 0.175526s | 0.9685x | MATCH | 0.169931s | 0.186269s | 0.9122x | MATCH |
| sweep_dense | 0.368322s | 0.387333s | 0.9509x | MATCH | 0.361876s | 0.379790s | 0.9528x | MATCH |
| sweep_arr | 0.372650s | 0.391517s | 0.9518x | MATCH | 0.378174s | 0.377507s | 1.0017x | MATCH |
| series_converge | – | – | – | MATCH | – | – | – | MATCH |
| global_lifetime | 0.061513s | 0.070936s | 0.8671x | MATCH | 0.062685s | 0.076781s | 0.8164x | MATCH |
| deep_recursion | – | – | – | MATCH | – | – | – | MATCH |
| arena_churn | 0.036094s | 0.058523s | 0.6167x | MATCH | 0.036213s | 0.060474s | 0.5988x | MATCH |
| linked_list | 1.921208s | 1.935285s | 0.9927x | MATCH | 1.957394s | 1.864684s | 1.0497x | MATCH |
| hash_ops | 1.044487s | 0.946544s | 1.1034x | MATCH | 1.083122s | 0.956476s | 1.1324x | MATCH |
| hash_ops_idio | 0.835190s | 0.792669s | 1.0536x | MATCH | 0.796586s | 0.770856s | 1.0333x | MATCH |
| enemy_swarm | 0.110882s | 0.128769s | 0.8610x | MATCH | 0.115656s | 0.137754s | 0.8395x | MATCH |
| recommender | 0.014799s | 0.015500s | 0.9547x | MATCH | 0.016356s | 0.016447s | 0.9945x | MATCH |
| ws_frame | 0.071743s | 0.069899s | 1.0263x | MATCH | 0.072203s | 0.070891s | 1.0185x | MATCH |
| fsm_dispatch | 0.175722s | 0.178181s | 0.9861x | MATCH | 0.179260s | 0.187095s | 0.9581x | MATCH |
| arena_bump | 0.385027s | 0.171954s | 2.2391x | MATCH | 0.375778s | 0.178955s | 2.0998x | MATCH |
| spsc_ring | 0.199204s | 0.085792s | 2.3219x | MATCH | 0.195097s | 0.094358s | 2.0676x | MATCH |
| bridge_glue | – | – | – | PASS | – | – | – | PASS |
| bridge_multi | – | – | – | UNAVAILABLE | – | – | – | PASS |
