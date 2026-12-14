---
schema: "codex-work-plan/v1"
created_at: "2026-12-14T17:59:54+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "5c1797af6b8e3f1574984aafdc625aeb580039c4"
supersedes: []
superseded_by: []
related: []
---

# native-pr-integration

## Purpose

Integrate upstream #236 #249 #250 #251 on 5c1797af6 without changing emitted program behavior.

## Approach and alternatives

Preserve contributor ancestry and combine overlapping solver work only with parity evidence. Reject divergence from reference closure, overwrite behavior or runtime output. Preserve rationale and document ownership architecture. Separate platform and export gaps from these analysis changes.

- No alternative selected yet; record any material tradeoff before implementation.

## Scope and documentation

Identify affected files, contracts and documentation before implementation.

## Verification

- Capture release runtime benchmark tables before and after, compare release output, constrained recursion, Memcheck and overwrite loops. Run build, Praetor, quick, conformance and full. Private logs in worktree parent under integration-*.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-14T17:59:54+01:00 — Plan created before implementation.

### 2026-12-14 scope amendment

#4 still fails an Apple-target Rust metadata probe with E0308. Derive
the fixed argument width from libc, preserve the variadic ABI, and run
the Apple Silicon check with Zig C dependencies. Prefer direct type
inference to a second target list. For #2 trace the exported ABI through
the generated header, archive and C consumer before deciding what remains.
Document confirmed behavior in the relevant architecture docs and BUGS.
Keep both reference-solver comparisons and Kani obligations from the PRs.
The baseline harness has built its runtime binaries before source changes.
Timing while other work runs is provisional. Compare all emitted binaries.

### 2026-12-14 CI and harness amendment

Upstream job 151838375566 failed before comparison without ARM binutils.
The local ten-program sample admitted four native oracles (floor five).
Install dependencies for this job only, exercise the documented 50-program
sample and require actual target comparisons including the repaired generic
fixture. Force a missing target to disprove the count. The benchmark script
also deleted the shared FFI object between #226 compilation and linking.
Remove both global cleanups and verify a populated cache survives a rebuild.
Keep benchmarks/RUNS.md local. Check CI controls, Bash syntax and QEMU.

### Integration evidence

All four heads retained their ancestry. The ordered worker returns
root-local component dependencies to the HIR reducer. The AST solver
retains epoch writes. One duplicated proof from the overlapping PRs
was removed after checking the two bodies were identical. Kani verified
all three storage harnesses. The focused run passed 126 reclamation tests.
The cross-output run compared 29 programs on AArch64. Removing the
generic fixture from the target worker input produced an incomplete
comparison and a diff naming that fixture. Apple Silicon cargo check passed
with Zig C tooling after E0308 on the original code. The C driver linked
the static archive and exercised both Bool inputs and CStr conversion.

The worker now has its own function so reduction and solving are separate.
Praetor flags nested adjacency traversal. Each component visits its own
members and outgoing edges, with ordered set insertion costs. The worklist
may revisit consumers on growth. No complexity waivers were added.

Upstream workspace job 151838375264 failed only the skeleton sweep because
the artifact predates the consumer checkout. Build locally in the workspace
job and run freshness before nextest. Keep the revision and checksum checks
and never touch timestamps. Test a workflow without this step first.

### Provisional runtime measurements

These are the harness results in seconds, before on 5c1797af6 and after
on the integrated compiler. Other jobs overlapped the baseline. The
harness checks output at a smaller bound than the timed run. Treat these
as diagnostic timings only. The optional Node bridge ran only on the
final pass. Of 42 ordinary builds, 41 matched byte for byte. The accelerator
executable differed across builds but matched when both compilers linked
against the same runtime archives.

| Workload | Before Briev | Before C | Before check | After Briev | After C | After check |
|---|---:|---:|---|---:|---:|---|
| ring_buffer | 0.0487s | 0.0511s | MATCH | 0.0472s | 0.0469s | MATCH |
| float_math | 0.0437s | 0.0508s | MATCH | 0.0574s | 0.0485s | MATCH |
| float_math_nonzero | 0.1440s | 0.1420s | MATCH | 0.1529s | 0.1560s | MATCH |
| sparse_dispatch | 0.0745s | 0.0660s | MATCH | 0.0522s | 0.0484s | MATCH |
| print_loop | 0.0245s | 0.0497s | MATCH | 0.0303s | 0.0520s | MATCH |
| nbody_newton | 3.4603s | 5.5561s | MATCH | 3.4654s | 5.4773s | MATCH |
| nbody_newton_accel | 1.6838s | 0.1020s | MATCH | 1.2676s | 0.0900s | MATCH |
| nbody_sqrt | 1.9517s | 2.3733s | MATCH | 1.9189s | 2.3368s | MATCH |
| nbody_sqrt_idio | 2.2338s | 2.6310s | MATCH | 2.1091s | 2.6001s | MATCH |
| fasta | 0.2009s | 0.2734s | MATCH | 0.2005s | 0.2559s | MATCH |
| fannkuch_redux | 0.0508s | 0.0516s | MATCH | 0.0536s | 0.0477s | MATCH |
| mandelbrot | 0.6347s | 0.5946s | MATCH | 0.6350s | 0.5767s | MATCH |
| kalman_filter_runtime | 0.4121s | 0.1430s | MATCH | 0.4111s | 0.1482s | MATCH |
| knucleotide | 0.1821s | 0.1773s | MATCH | 0.1900s | 0.1812s | MATCH |
| cancel_math | 0.0505s | 0.0563s | MATCH | 0.0425s | 0.0525s | MATCH |
| bit_clear | 0.0002s | 0.0002s | MATCH | 0.0001s | 0.0005s | MATCH |
| queue_drain | 0.0275s | 0.0448s | MATCH | 0.0277s | 0.0573s | MATCH |
| queue_drain_sym | 0.0267s | 0.0426s | MATCH | 0.0269s | 0.0507s | MATCH |
| queue_drain_idio | 0.0005s | 0.0684s | MATCH | 0.0002s | 0.0502s | MATCH |
| stack_push_pop | 0.0313s | 0.0676s | MATCH | 0.0203s | 0.0425s | MATCH |
| interval_step | 0.0582s | 0.0555s | MATCH | 0.0559s | 0.0663s | MATCH |
| telemetry_stream | 0.1407s | 0.1680s | MATCH | 0.1355s | 0.1281s | MATCH |
| pid_control | 0.3368s | 0.3228s | MATCH | 0.3071s | 0.3038s | MATCH |
| matrix_pipeline | 0.2483s | 0.5123s | MATCH | 0.2610s | 0.4698s | MATCH |
| accumulator_flush | 0.0834s | 0.1233s | MATCH | 0.0772s | 0.1213s | MATCH |
| sweep_sparse | 0.1553s | 0.1323s | MATCH | 0.1616s | 0.1484s | MATCH |
| sweep_mid | 0.1444s | 0.3093s | MATCH | 0.1410s | 0.2800s | MATCH |
| sweep_dense | 0.2999s | 0.3668s | MATCH | 0.3122s | 0.3551s | MATCH |
| sweep_arr | 0.3099s | 0.3793s | MATCH | 0.3046s | 0.3639s | MATCH |
| series_converge | 0.0004s | 0.0003s | MATCH | 0.0005s | 0.0002s | MATCH |
| global_lifetime | 0.0265s | 0.0846s | MATCH | 0.0242s | 0.0657s | MATCH |
| deep_recursion | 0.0001s | 0.0004s | MATCH | 0.0004s | 0.0003s | MATCH |
| arena_churn | 0.0490s | 0.1285s | MATCH | 0.0339s | 0.1051s | MATCH |
| linked_list | 1.1723s | 2.5450s | MATCH | 0.8717s | 1.6581s | MATCH |
| hash_ops | 0.9852s | 1.0141s | MATCH | 0.9135s | 0.8622s | MATCH |
| hash_ops_idio | 2.7268s | 0.9073s | MATCH | 2.0080s | 0.7138s | MATCH |
| enemy_swarm | 0.1476s | 0.1592s | MATCH | 0.0944s | 0.1094s | MATCH |
| recommender | 0.0151s | 0.0124s | MATCH | 0.0122s | 0.0116s | MATCH |
| ws_frame | 0.0185s | 0.0155s | MATCH | 0.0146s | 0.0158s | MATCH |
| fsm_dispatch | 0.1885s | 0.2431s | MATCH | 0.1475s | 0.1784s | MATCH |
| arena_bump | 0.6006s | 0.0579s | MATCH | 0.5500s | 0.0479s | MATCH |
| spsc_ring | 0.2696s | 0.0988s | MATCH | 0.1824s | 0.0799s | MATCH |
| bridge_glue | done |  | MATCH | done |  | MATCH |
| bridge_multi | done |  | PASS | done |  | PASS |

### Python boundary amendment

The new Bool export exposed an undeclared parameter in the Python C
shim. Add the missing i8 protocol templates in lib/glue/python, check
arity before indexing fastcall arguments, and assert Python bool identity,
wrong types and wrong counts. Re-run the integration gates.
