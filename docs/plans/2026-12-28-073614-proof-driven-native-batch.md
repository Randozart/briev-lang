---
schema: "codex-work-plan/v1"
created_at: "2026-12-28T07:36:14+01:00"
timezone: "Europe/Amsterdam"
status: "in_progress"
baseline_commit: "9907e8edb272466aad2b2fd5960de1c0c3f7841f"
supersedes: []
superseded_by: []
related: []
---

# proof-driven-native-batch

## Purpose

Advance the 16 agreed lanes from 9907e8edb with priority on trustworthy loop and effect evidence, memory safety and reduced compile and runtime costs.

## Approach and alternatives

Isolate leaf suspension in actual LLVM and compare linked output. Require resolved identity, no observation of region state and rejection controls. Preserve prior rationale, update ROADMAP, BUGS and HIR architecture, SPEC and examples for changed syntax. Reject name matching, guessed effects, unverified reuse and adverse or inconclusive timings.

- Prefer conservative unknown effects to unsupported precision.

## Scope and documentation

Direct effects and reactive progress in AST and HIR, with no grammar change.

## Verification

- Clean full runtime tables before and after performance changes, focused disproof and positive controls, quick plus conformance, build, Praetor, linked IR checks and full workspace before shared push. Qualify devices separately.

## Results and evidence

See below for the first integration and remaining qualification.

## Change history

- 2026-12-28T07:36:14+01:00 — Plan created before implementation.

## First integration boundary

Start in `src/hir/fact_layer.rs`. Check forwarding through reordered arguments,
multiple call sites, recursion, globals and shadows against resolved identities.
A callee parameter ID cannot establish the fate of a caller binding without
the actual argument. Keep conservative fallback for opaque actuals. Preserve
existing lifetime contracts and negative tests. Update HIR authority, BUGS and
the roadmap. Keep the staging of asymmetric contracts until both nested-list
and authored-truth controls pass. Do not select leaf elision from a purity flag.

The concurrent assignments cover declaration identity, progress, effects,
ownership, solver propagation, invalidation, gate latency, suspension, field
loads, accelerator fallback, independent timing, contract parser, formatting,
environment providers, proof mutation and application qualification. Compare
against the [previous wave](2026-12-27-225426-qualification-and-ownership-wave.md).
Private run directory `briev-proof.K7amSJDf`. Preserve the two unrelated dirty
files. Builds of snapshots use separate target directories.

### First integration results · 28 December 2026

**H1–H3.** A stale range survived a write through two wrappers with
reordered arguments. The pre-change test did not report AddressEscape for
the written local. The corrected summary translates parameter writes through
each resolved argument list, including recursive permutations. The sibling
argument keeps its range. Repeated calls to one target contribute the union
of the affected arguments. Computed and unproved local storage is unknown.
The [architecture note](../architecture/hir-authority.md#call-substitutions-and-transition-identity--28-december-2026)
records the boundary. Transitive parameter reads still conservatively block
LLVM argument-only attributes. An independent review suggested a direct
global argument would lose its read. The expression visitor already records
that read before merging callee effects. Do not remove the conservative
read restriction without independent provenance and emitted IR checks.

**Progress.** Before this change the graph reported natural exit when a
local counter shadowed the global guard variable. Both AST and HIR now
reject that update. A literal positive net change remains eligible. An
unknown subtrahend in `(counter + 1) - step` can cancel the step entirely.
Refuse the old assumption of unit progress. Graph nodes retain their
callable IDs, checked at shape and fact assembly. This is a partial
migration. The public shape map still uses names. Focused tests passed
81 cases. No end-to-end wrong output is inferred from either defect.

### Region suspension experiment · P1, P7, P10

The baseline generated 42 LLVM modules. A text census found 71 possible
leaf bodies in 41 modules. This is a measurement filter, never a proof.
In private copies remove the suspend and restore calls only when no remaining
call, invoke, callbr, saved-frame use or named region reference occurs.
Link both arms with clang -O3 -flto -march=native -ffp-contract=off,
function and data sections, linker garbage collection, briev_rt.c and libm.
The accelerator case additionally requires the two built runtime archives,
pthread and dl. Set BRIEV_ACCEL_DEVICE=cpu for that comparison. Require
nonempty byte-identical output from both arms and C before and throughout
six rotations. Measure child user CPU seconds. These provisional means
were measured under concurrent compilation on the baseline revision.

| Workload | Bound | Reference | Experiment | C |
|---|---:|---:|---:|---:|
| spsc_ring | 50,000,000 | 0.19443 | 0.18283 | 0.08207 |
| sparse_dispatch | 50,000,000 | 0.05542 | 0.05969 | 0.05289 |
| nbody_newton_accel, BODYCOUNT 2048 | 50,000 | 0.89846 | 0.91457 | 0.11245 |

Reject blanket elision. The ring improved by 6% and the other two means
increased. No host-independent speedup is established. A safe rule must
exclude publication, allocation, cleanup, callbacks, opaque operations,
implicit runtime calls and every other region observer, then retain a
benefit on independent workloads. No change to device selection or atomics.

### Remaining parallel work

DeepSeek V4.1 Flash identified the forwarding defect and proposed carrying
callable identity. The implementation uses actual substitutions in place
of escaping every sibling. Agnes supplied safety and test latency controls.
The free Bytez request was rejected and several free tasks hit output limits.
Two truncated DeepSeek briefs were retried with shorter scopes. These workers
received selected public excerpts or standalone tasks. No application source
was sent. Review proposals remain separate from test results.

| Lanes | Next acceptance evidence |
|---|---|
| 01–03 | Extend ID checks to all transition reads and writes. Verify step direction, interference and exits before relying on progress. |
| 04–05 | Test mutually exclusive consumption. Compare delayed reader flattening with the existing exhaustive solver, including late aliases and cycles. |
| 06–07 | Mutate missing and higher-priority imports through typed reuse. Profile duplicate builds without removing test obligations. |
| 08–11 | Separate atomic ordering and field reloads from region overhead. Verify linked fallback on real geometry and forced devices. Repeat timings under controlled load. |
| 12–13 | Add written-side provenance before parsing asymmetric delimiters. Preserve the valid nested list predicate, written truth, invert and watchdogs across formatter and verifier. |
| 14 | Bind environment registry rows to target and instance before enabling aliases, missing and ambiguous provider diagnostics. |
| 15 | Challenge descriptor consumers with a mismatched revision or callable and check refusal. The review's claim of a missing residual accessor was incorrect. |
| 16 | Requalify current AssemBLOCK and Rubedo revisions, target devices and historical ledger. Baseline compiler checks do not qualify these applications. |


### Runtime controls

Clean locked release builds at the baseline and with the four modified
Rust sources used BENCH_REPS=1 and the full runtime suite. The 42 generated
LLVM modules matched byte for byte. Timings are provisional single samples
under concurrent load. No timing difference is attributed to the change.

| Workload | Before | C | Ratio | After | C | Ratio | Both |
|---|---:|---:|---:|---:|---:|---:|---|
| ring_buffer | 0.080899s | 0.083225s | 0.9720x | 0.078923s | 0.070854s | 1.1138x | MATCH |
| float_math | 0.048881s | 0.082045s | 0.5957x | 0.053364s | 0.097802s | 0.5456x | MATCH |
| float_math_nonzero | 0.200001s | 0.211241s | 0.9467x | 0.169200s | 0.201654s | 0.8390x | MATCH |
| sparse_dispatch | 0.053538s | 0.058484s | 0.9154x | 0.079849s | 0.056297s | 1.4183x | MATCH |
| print_loop | 0.034100s | 0.052341s | 0.6514x | 0.033903s | 0.061673s | 0.5497x | MATCH |
| nbody_newton | 4.864682s | 7.406123s | 0.6568x | 4.848778s | 7.300322s | 0.6641x | MATCH |
| nbody_newton_accel | 0.960058s | 0.109085s | 8.8010x | 0.917293s | 0.106316s | 8.6279x | MATCH |
| nbody_sqrt | 2.418443s | 3.319358s | 0.7285x | 2.408652s | 3.303629s | 0.7290x | MATCH |
| nbody_sqrt_idio | 1.874386s | 1.986291s | 0.9436x | 1.878827s | 2.004119s | 0.9374x | MATCH |
| fasta | 0.244495s | 0.286302s | 0.8539x | 0.224980s | 0.287197s | 0.7833x | MATCH |
| fannkuch_redux | 0.067359s | 0.052210s | 1.2901x | 0.066694s | 0.060980s | 1.0937x | MATCH |
| mandelbrot | 0.715942s | 0.704060s | 1.0168x | 0.721463s | 0.651712s | 1.1070x | MATCH |
| kalman_filter_runtime | 0.472203s | 0.504858s | 0.9353x | 0.453146s | 0.486972s | 0.9305x | MATCH |
| knucleotide | 0.220827s | 0.212257s | 1.0403x | 0.211133s | 0.219586s | 0.9615x | MATCH |
| cancel_math | 0.047633s | 0.068706s | 0.6932x | 0.053230s | 0.067669s | 0.7866x | MATCH |
| bit_clear | — | — | — | — | — | — | MATCH |
| queue_drain | 0.088506s | 0.082222s | 1.0764x | 0.100564s | 0.082347s | 1.2212x | MATCH |
| queue_drain_sym | 0.035230s | 0.055950s | 0.6296x | 0.034124s | 0.057077s | 0.5978x | MATCH |
| queue_drain_idio | 0.194387s | - | N/A | 0.212171s | - | N/A | PASS |
| stack_push_pop | 0.060007s | 0.067666s | 0.8868x | 0.071766s | 0.059878s | 1.1985x | MATCH |
| interval_step | 0.059586s | 0.067760s | 0.8793x | 0.068126s | 0.068248s | 0.9982x | MATCH |
| telemetry_stream | 0.154106s | 0.152547s | 1.0102x | 0.176233s | 0.152176s | 1.1580x | MATCH |
| pid_control | 0.362273s | 0.346885s | 1.0443x | 0.378503s | 0.348280s | 1.0867x | MATCH |
| matrix_pipeline | 0.296710s | 0.289749s | 1.0240x | 0.298047s | 0.289541s | 1.0293x | MATCH |
| accumulator_flush | 0.103495s | 0.141809s | 0.7298x | 0.099869s | 0.144783s | 0.6897x | MATCH |
| sweep_sparse | 0.182634s | 0.165049s | 1.1065x | 0.184693s | 0.166946s | 1.1063x | MATCH |
| sweep_mid | 0.168317s | 0.197911s | 0.8504x | 0.176272s | 0.185898s | 0.9482x | MATCH |
| sweep_dense | 0.366414s | 0.380355s | 0.9633x | 0.364519s | 0.398431s | 0.9148x | MATCH |
| sweep_arr | 0.366282s | 0.389986s | 0.9392x | 0.379485s | 0.381826s | 0.9938x | MATCH |
| series_converge | — | — | — | — | — | — | MATCH |
| global_lifetime | 0.069302s | 0.081115s | 0.8543x | 0.067721s | 0.078662s | 0.8609x | MATCH |
| deep_recursion | — | — | — | — | — | — | MATCH |
| arena_churn | 0.039518s | 0.058181s | 0.6792x | 0.040577s | 0.067691s | 0.5994x | MATCH |
| linked_list | 1.717485s | 1.682579s | 1.0207x | 1.790319s | 1.767428s | 1.0129x | MATCH |
| hash_ops | 0.751526s | 0.676336s | 1.1111x | 0.766951s | 0.714892s | 1.0728x | MATCH |
| hash_ops_idio | 0.745535s | 0.616428s | 1.2094x | 0.690284s | 0.631349s | 1.0933x | MATCH |
| enemy_swarm | 0.121255s | 0.102965s | 1.1776x | 0.117955s | 0.134196s | 0.8789x | MATCH |
| recommender | 0.012791s | 0.013561s | 0.9432x | 0.015345s | 0.012009s | 1.2777x | MATCH |
| ws_frame | 0.068096s | 0.068780s | 0.9900x | 0.062429s | 0.063357s | 0.9853x | MATCH |
| fsm_dispatch | 0.140918s | 0.149131s | 0.9449x | 0.179665s | 0.188235s | 0.9544x | MATCH |
| arena_bump | 0.380623s | 0.186620s | 2.0395x | 0.363739s | 0.168761s | 2.1553x | MATCH |
| spsc_ring | 0.193018s | 0.083412s | 2.3140x | 0.211541s | 0.079201s | 2.6709x | MATCH |
| bridge_glue | — | — | — | — | — | — | PASS |
| bridge_multi | — | — | — | — | — | — | PASS |
