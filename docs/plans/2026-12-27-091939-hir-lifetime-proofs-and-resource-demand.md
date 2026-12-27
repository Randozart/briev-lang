---
schema: "codex-work-plan/v1"
created_at: "2026-12-27T09:19:39+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "5c008773692ddf2fc330319ef7df3bb41ea49e0d"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-26-224951-native-stability-parallel-batch.md", "docs/plans/2026-12-26-195257-native-stability-hir-programme.md"]
---

# Sound HIR lifetime proofs, bounded analysis and resource demand

## Purpose

Prevent false reclamation proofs, bound compiler work on branching programs and qualify AssemBLOCK without changing Briev syntax or requiring storage annotations.

## Approach and alternatives

Establish executable counterexamples first. Repair the proof rules, share identity on the final HIR revision and bound the work needed to derive facts. In parallel, measure and remove resource requests that have no consumer.

- A blanket switch to tracked allocation preserves cleanup but loses valid optimizations. Use tracking as the conservative fallback for individual unproved obligations.

## Scope and documentation

Compiler analysis, native proof consumers, diagnostics, behavioral tests and application qualification. This plan records research and authorizes no release or issue transition.

## Verification

- Compare per-site proofs, emitted IR and native allocation balance. Check work counts, diagnostic parity, browser behavior and runtime benchmarks independently.

## Delivery order

This advances the [HIR programme](2026-12-26-195257-native-stability-hir-programme.md) and refines the application, resource and ownership investigations in the [parallel batch](2026-12-26-224951-native-stability-parallel-batch.md). Guarded binding and one-sided contract work remain separate. The full application failed in allocation lifetime analysis after the ownership solver finished. Replacing that solver is outside this plan.

| Work | Can start | Evidence required to integrate |
|---|---|---|
| A. Reproduction and measurement | Immediately | Failing native and compiler controls with known positive cases |
| B. Sound lifetime decisions | After A | Choice, null, call and repeated-instance cases pass while direct frees still avoid tracking |
| C. Shared HIR identities | Audit alongside A, integrate after B | Every consumed identity resolves on the same HIR revision and the proof suite remains green |
| D. Bounded analysis | Measure alongside A, integrate after C | No false grants, preserved precision controls and bounded work under stress |
| E. Demand-driven resource analysis | Independently alongside A | Zero unused requests and identical decisions on real consumers |
| F. Integrated qualification | After B–E | Native, compiler, runtime and full browser evidence on one revision |

Use separate worktrees for independent changes. One integrator owns the analysis ordering in [backend/mod.rs](../../src/backend/mod.rs). Keep the lifetime changes sequential in [allocation_lifetime.rs](../../src/hir/allocation_lifetime.rs). Rebase E on the corrected compiler and repeat its measurements before combining results. Commit each verified step with its controls and evidence. No implementation has landed under this plan.

## A. Make the evidence reproducible

The 26–27 December investigations used compiler source `43e6ee7e9`. Only a plan changed between that revision and `5c0087736`. The release SHA-256 was `7b6964c4b0103e55e2c1a977042c5d05e19e5b29dcf7f577e935488a402441d4`. Private evidence is indexed under `briev-native-batch.HduO3K` in the investigating host's cache. See `investigation/investigation.md`, `followup/report.md`, `followup/results`, the runtime-bound TSVs and `backend-checkpoints.log`. Promote minimal, independently reproducible fixtures into the suite. No test may require that cache, a private application checkout or a debugger offset from the old binary.

Start with [allocation lifetime tests](../../tests/allocation_lifetime.rs). The following two inputs exercise different defects. For the first, allocate two 4096-byte blocks before a Boolean choice and free only the selected pointer. For the second, overwrite a pointer with a new allocation each iteration and release only the final value. Drive each callable 100 times, alternating the Boolean and supplying the loop bound at runtime. Use fresh processes and outputs.

| Observed case | Successful allocations | Matched frees | Required behavior |
|---|---:|---:|---|
| Choose between two allocated pointers, directly or inside a helper | 200 | 100 | Retain cleanup for every unselected object |
| Assign in statement match, including an unchanged arm | 200 | 100 | Same guarantee as expression selection |
| Select the first pointer or null, free the second separately | 200 | 150 | A null result cannot clear an unrelated live allocation |
| Allocate inside the chosen arm only | 100 | 100 | Preserve valid conditional proof |
| Overwrite in a loop with runtime bound 8 | 800 | 100 | Cover earlier instances as well as the final one |
| Allocate and free inside each iteration, bound 8 | 800 | 800 | Preserve direct release without unnecessary records |
| Eight independent optional allocations, all 256 input combinations | 1,024 | 1,024 | Retain all eight valid site proofs |

These are measured default-emitter counts. For the repeated allocation case the fallback freed 800 of 800. Both emitters reported the erroneous proof for the original pointer choice. Emitter parity alone cannot certify soundness.

1. Compare proof membership for each identified site, raw IR, verified optimized IR and the final linked executable. Exercise both settings of `BRIEV_HIR_EMIT`, unoptimized builds and the release LTO pipeline. Include runtime bounds 0, 1, 2, 3 and 8. The constant three-trip case reported 300 allocations and 100 frees at O0, but only 100 balanced allocations at O3. Legal elimination can conceal a false proof.
2. Count successful payload allocations and pointer-matched releases through managed shutdown. Exclude bookkeeping, detect counter overflow, missing instrumentation, duplicate or unmatched frees and abnormal exit. Allow address reuse. Include zero-trip controls and a positive observation floor in a configuration where allocation survives. Never require unobservable storage to materialize solely to satisfy a test.
3. Force an invalid grant and a missing release independently. Confirm each gate fails for the intended reason and record that evidence with the gate. Retain the direct-free, conditional skip, escaping store and recursive linked-list controls. Add the confirmed failures and reproductions to [BUGS.md](../../BUGS.md) with the implementation.

## B. Repair the proof before merging more paths

**An allocation site may omit its cleanup record only if every successful dynamic allocation it produces is covered on every relevant path, with no disqualifying escape.** Track separately which objects a value might denote, which objects could still require cleanup and which objects a particular operation definitely discharges. Preserve the existing treatment of actual null allocations.

For each outstanding object, consider the incoming paths where that object exists and still needs release. A value can discharge its obligation only when it denotes that object on every such path. Preserve the difference between an absent object and an existing object that the selected pointer does not denote. Dropping null before counting targets loses this distinction. In the small two-site model, granting every possible target gave 24 false grants across 64 ordered branch pairs. A singleton rule ignoring null still gave 16. Requiring identical non-null targets lost 24 of 32 legitimate grants. Recreate this finite reference by enumerating each live subset and choosing null or one live member on each arm. Compare the candidate against concrete releases independently of its own transfer functions.

- Trace expression and statement joins, block tails, early exits, casts, consuming assignments, null tests, release hints, field coverage, direct frees and helper summaries. Apply the same rule to every consumer. A possible escape must remain visible. Distinguish lack of a cleanup proof from proof that dereferencing or freeing a pointer is safe.
- Separate zero trips, backedges, breaks, returns and final loop exits. A site ID can represent many allocations. Prove discharge before re-entry, establish a separate all-instance argument for a structure such as a reclaimed chain, or keep tracking. Releasing the last instance cannot retire its predecessors.
- Validate summaries under aliased parameters, skipped frees, unknown callees, recursion and partial traversal. Do not publish provisional conclusions to callers. When an optional proof fails, retain records for affected sites and invalidate dependent grants. Required safety checks and diagnostics still run.
- Inspect [LLVM reclamation](../../src/backend/llvm/reclamation.rs) and both expression paths for stale or differently interpreted facts. Reject any revision that merely hides the incorrect decision by ignoring it globally.

## C. Establish one source of identity on final HIR

| Question | Authority to use or establish |
|---|---|
| Which declaration does the name denote? | [HirValueKey](../../src/hir/ownership.rs) and the [guard binding design](2026-12-26-213628-guard-declaration-identity.md) |
| Which write produced this value? | [ValueVersion and branch generations](../../src/hir/fact_layer.rs) |
| Where was an allocation requested? | Allocation expression NodeId scoped to the current HIR revision |
| Which instances are still outstanding? | A lifetime obligation for one or potentially many executions, with explicit uncertainty |

The backend currently inserts owned releases, computes allocation lifetimes with name-keyed locals, then builds the fact layer. Inventory the dependencies and missing use IDs first. Make scoped bindings and generations available once after insertion and before lifetime decisions. Prefer extracting the shared prerequisites if moving the full layer would introduce a cycle. Reject a second whole-program fact build. Do not introduce runtime object IDs as a language requirement.

Check initializer lookup before shadowing, consumed outer values, conditional revival, pattern bindings, foreach items, synthesized statements, aliases across writes and same-spelling callables. Compare proof sets and diagnostics before and after the migration, explaining every difference. Force a missing identity and a stale revision to demonstrate refusal. Keep source names for reflection and diagnostics. Update [HIR authority](../architecture/hir-authority.md), ownership and lifetime API comments and the backend ordering rationale in the same commit. Preserve existing provenance and the reasons for both emission modes.

## D. Bound work without discarding useful proofs

The baseline reached 256 states after eight continuing equality guards and 1,024 after ten. Repeating the same condition also doubled the vector. At 18 guards the combined facts interval was 4.636 seconds and peak RSS 455,036 KiB, versus 0.040 seconds and 57,552 KiB for terminal arms. These single-run timings overlapped another profile. Two eight-guard controls both reached 256 states, one assigning null to already-null locals and one with 256 genuinely feasible outstanding subsets. Deduplicating whole states cannot bound the latter.

1. Separate lifetime and fact-layer timers. Record reached callables, allocations, exits, live relations, peak alternatives, heap depth, summary rounds, invalidations, retained grants and conservative refusals. Distinguish wall time from worker totals. Validate nonzero work on the existing solver before comparing candidates.
2. Compare per-object facts with limited conditional relationships against full path histories on bounded examples. Join equivalent predecessors at structured boundaries. Revisit only dependent facts when inputs change. Widen repeated instances at backedges. Bound forward splits, heap paths and call contexts as well as iteration counts. Keep genuinely unknown facts conservative.
3. Test 4, 8, 10, 12, 14, 16 and 18 guards, then larger candidate-only sizes under a memory limit. Vary independent allocations separately from irrelevant guards. On fixed obligations, doubling the number of irrelevant guards must not double live state per guard. Establish and justify a numeric work ceiling from measured relation sizes before landing. Demonstrate that forced path enumeration violates it. Reject a speedup caused by reaching fewer required sites or dropping the eight valid optional-allocation proofs.
4. Force budget exhaustion in one helper. Confirm tracking is restored transitively and independent proven sites remain eligible. The reduced AssemBLOCK instruction formatter must finish under the previous 2 GiB virtual limit. The earlier failure cloned a lifetime state in a continuing guard. No evidence identifies that function as the first failure in the full program.

## E. Request resource summaries only when consumed

AssemBLOCK spent 339.918 seconds from the first array-region entry to the concurrency gate and 333.971 seconds from the second to the thread gate. There were zero eligible nodes and zero planned workers. These intervals include map finalization. Their sum is an opportunity to measure, not a projected speedup. Checked HIR completed in 1.586 seconds.

- In the [concurrency gate](../../src/analysis/concurrency_gate.rs), reuse the existing eligible list. Request effects once on the first pair surviving sampled exclusion and satisfiability. Avoid evaluating predicates twice. Preserve ordering, overlap classification and unknown-pointer diagnostics.
- In [thread planning](../../src/analysis/thread_plan.rs) and [the driver](../../src/compile.rs), validate pins, compute assignments and emit advisories first. Check for reactive nodes on distinct effective workers, including default and explicit-any placement on worker zero. A single node pinned to 1 and two nodes both pinned to 1 each reported worker count 2. That count is the largest pin plus one.
- Preserve live guard mutation checks, ordered sampling, local interference and transitive effects of definitions. A sampled exclusion in the first gate cannot exempt a live worker check. Keep [base effects and affine regions](../../src/analysis/resource_effects.rs) available to all other consumers. Defer cross-stage caching until normalized bodies, plugins, bindings, constants, target, arena inputs and results can be proven equivalent.
- Test zero and one node, same-pin nodes, exclusive guards, implicit workers, pointer callees, unknown indices, recursion and visible sinks. Adjacent ranges must pass. Writes to `acc[0..8)` and `acc[4..12)` must still diagnose `acc[4..8)`. Use a supplier that fails if invoked without demand and count at least one real request for a dependent pair. Compare complete maps where requested, assignments, diagnostics and order against eager execution. Require zero unused full traversals for the saved application.

Update the gate and resource API comments and document which HIR revision and which consumer own each decision. Keep configuration and language behavior unchanged.

## F. Integrated acceptance

1. Rebuild the integrated release and record the source and tool hashes, target, flags and cache state. Run the repository quick gate, complementary compiler conformance tests with a positive count, warning and changed-directory checks, targeted lifetime, binding, concurrency and IR tests, then the full gate before pushing shared analysis. Record unavailable proof or device checks explicitly. Kani remains opt-in.
2. Repeat the [application qualification protocol](2026-12-26-224951-native-stability-parallel-batch.md#a-qualify-335-end-to-end) on AssemBLOCK `ecd96d1` with direct equality between predictsStrictRead and allowsRead restored. Use empty output directories, both reduced emission modes, all Boolean combinations and the mixed-width rejection control. The prior full run entered lifetime analysis at 961,852 KiB RSS and reached 23,511,304 KiB before aborting under a 24 GiB address-space cap. The stack ended in State cloning under step_guarded. Record the compiler's own exit status, peak RSS, swap, elapsed time, last phase and fresh bundle hash. A zero debugger exit alone previously masked SIGABRT.
3. Require a completed build within that memory cap. Record progress at 900 seconds and measure a separate uninstrumented run. Chromium must load stage 42 without page errors. Cell 3 must accept Refuse and reject Allow. Cell 4 must do the reverse. Observe all four feedback transitions. Invert one expectation to prove the check fails. Keep [#335](https://github.com/Randozart/briev-lang/issues/335) unqualified until the full case passes on the integrated revision.
4. Compare the candidate with its immediate parent and the locked baseline where applicable. Measure resource demand, lifetime work and end-to-end time separately. For any proposed code generation optimization, first test the actual generated IR under the harness link flags, check output across a print boundary and interleave reference, experiment and C runs. Inspect the linked binary. Reject refuted hypotheses. Preserve a correct conservative decision while investigating any lost precision or regression.
5. Record all before and after rows, geometry, sample counts, correctness, unavailable checks, compiler hashes and explanations in a new dated results record linked to this plan. No runtime regression may be dismissed without the repository's controlled baseline comparison. An incomplete browser run, a newly missed release or a false proof blocks sign-off.

## Runtime reference before implementation

Clean isolated release at `43e6ee7e9`, identical compiler hash to the investigated release. Intel Xeon E5-2697A v4, clang 23.1.5, five samples per timed row in the runtime harness. Values are mean child user CPU seconds. Ratios divide Briev by C. All 38 timed comparisons matched output. Three additional correctness rows matched. The optional Node koffi dependency was unavailable. Some low-priority diagnostics overlapped, so remeasure on the actual clean parent before performance work. There are no candidate results yet.

| Benchmark | Briev s | C s | Ratio | Winner or class | Check |
|---|---:|---:|---:|---|---|
| ring_buffer | 0.076549 | 0.076842 | 0.9961x | Briev | MATCH |
| float_math | 0.059782 | 0.094777 | 0.6307x | Briev | MATCH |
| float_math_nonzero | 0.172442 | 0.185326 | 0.9304x | Briev | MATCH |
| sparse_dispatch | 0.055477 | 0.050436 | 1.0999x | C | MATCH |
| print_loop | 0.032487 | 0.053250 | 0.6100x | Briev | MATCH |
| nbody_newton | 4.854964 | 7.332076 | 0.6621x | Briev | MATCH |
| nbody_newton_accel | 0.859874 | 0.118489 | 7.2569x | C | MATCH |
| nbody_sqrt | 2.442925 | 3.289628 | 0.7426x | Briev | MATCH |
| nbody_sqrt_idio | 1.795885 | 1.935309 | 0.9279x | Briev | MATCH |
| fasta | 0.235604 | 0.294278 | 0.8006x | Briev | MATCH |
| fannkuch_redux | 0.059332 | 0.058036 | 1.0223x | C | MATCH |
| mandelbrot | 0.697868 | 0.640175 | 1.0901x | C | MATCH |
| kalman_filter_runtime | 0.465541 | 0.480403 | 0.9690x | Briev | MATCH |
| knucleotide | 0.209458 | 0.213352 | 0.9817x | Briev | MATCH |
| cancel_math | 0.050658 | 0.065607 | 0.7721x | Briev | MATCH |
| bit_clear | — | — | — | correctness-only | MATCH |
| queue_drain | 0.095266 | 0.076420 | 1.2466x | C | MATCH |
| queue_drain_sym | 0.032733 | 0.055227 | 0.5926x | Briev | MATCH |
| queue_drain_idio | 0.207429 | — | N/A | native | PASS |
| stack_push_pop | 0.064846 | 0.066102 | 0.9809x | Briev | MATCH |
| interval_step | 0.062619 | 0.066615 | 0.9400x | Briev | MATCH |
| telemetry_stream | 0.153624 | 0.159529 | 0.9629x | Briev | MATCH |
| pid_control | 0.355945 | 0.343462 | 1.0363x | C | MATCH |
| matrix_pipeline | 0.302515 | 0.282695 | 1.0701x | C | MATCH |
| accumulator_flush | 0.082371 | 0.142006 | 0.5800x | Briev | MATCH |
| sweep_sparse | 0.196746 | 0.161690 | 1.2168x | C | MATCH |
| sweep_mid | 0.174393 | 0.179291 | 0.9726x | Briev | MATCH |
| sweep_dense | 0.362528 | 0.384879 | 0.9419x | Briev | MATCH |
| sweep_arr | 0.367347 | 0.385520 | 0.9528x | Briev | MATCH |
| series_converge | — | — | — | correctness-only | MATCH |
| global_lifetime | 0.071610 | 0.076730 | 0.9332x | Briev | MATCH |
| deep_recursion | — | — | — | correctness-only | MATCH |
| arena_churn | 0.038544 | 0.061585 | 0.6258x | Briev | MATCH |
| linked_list | 1.778385 | 1.762998 | 1.0087x | C | MATCH |
| hash_ops | 0.793632 | 0.708818 | 1.1196x | C | MATCH |
| hash_ops_idio | 0.630533 | 0.612182 | 1.0299x | C | MATCH |
| enemy_swarm | 0.115292 | 0.126237 | 0.9132x | Briev | MATCH |
| recommender | 0.016425 | 0.014996 | 1.0952x | C | MATCH |
| ws_frame | 0.070328 | 0.064791 | 1.0854x | C | MATCH |
| fsm_dispatch | 0.161741 | 0.177993 | 0.9086x | Briev | MATCH |
| arena_bump | 0.358205 | 0.176004 | 2.0352x | C | MATCH |
| spsc_ring | 0.202771 | 0.082755 | 2.4502x | C | MATCH |
| bridge_glue | — | — | — | bridge | PASS |
| bridge_multi | — | — | — | bridge | UNAVAILABLE |

## Design references

These are implementation comparisons inspected during research. No external compiler suite was run.

- [LLVM BasicAA selection and merge](https://github.com/llvm/llvm-project/blob/llvmorg-20.1.8/llvm/lib/Analysis/BasicAliasAnalysis.cpp#L1378-L1425) preserves agreement on corresponding arms. Alias identity alone cannot establish lifetime coverage.
- [Rust initialized places](https://github.com/rust-lang/rust/blob/1.90.0/compiler/rustc_mir_dataflow/src/impls/initialized.rs#L129-L137) separates possible from definite facts and identifies where dynamic tracking is useful.
- [Clang flow-sensitive analysis](https://github.com/llvm/llvm-project/blob/llvmorg-20.1.8/clang/lib/Analysis/FlowSensitive/TypeErasedDataflowAnalysis.cpp#L516-L558) demonstrates backedge widening and bounded visits. Briev also needs bounds on forward branching.
- Blood `ba9c35b`, `compiler/query/schema.blood` and `compiler/query/wave/work_budget_tests.blood` distinguish lazy products from eager diagnostics and check both positive coverage and work ceilings. Adopt the measurement discipline without importing a query engine.

## Results and change history

- 2026-12-27T09:19:39+01:00 — Plan created from the two investigations. The tables above are baseline evidence. Implementation, controlled comparisons and integrated qualification remain pending. Preserve this record and link subsequent dated decisions and results.

### 2026-12-27 implementation and verification

The first two integration regressions failed on the old lifetime logic,
with both allocations of a pointer choice and the repeated site using
plain allocation. The initial corrected build passed those regressions
and the existing recursive list control. The implementation then
connected lifetime analysis to the post-release-insertion fact layer
and added tests for missing identity, conditional origins and transfer
exhaustion. The transfer limit is 32,768 expression or statement visits
per callable per round. It is a conservative ceiling for optional
analysis and can be revisited with precision and work measurements.

Agnes 3.0 Flash supplied a resource-gate proposal and positive test cases.
Integration kept gate inputs separate and uses a single lazy map per
gate. GLM 4.7 Flash reviewed the repeated-site approach after a narrower
retry. The branch and loop transfers were checked against the local HIR.

Final commands include the quick gate, complementary conformance
selection, build, changed-directory Praetor checks, focused lifetime and
gate tests, native allocation probes and the fresh AssemBLOCK Chromium
qualification. Store logs and outputs under the private run directory
named by the completion report.
