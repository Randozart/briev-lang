---
schema: "codex-work-plan/v1"
created_at: "2026-12-26T15:39:29+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "e8470a3a5c777027989234c94c9edfbf7f8a1a7f"
supersedes: []
superseded_by: []
related: []
---

# accelerator-cpu-fallback-ssa

## Purpose

Reuse the Briev counted SSA loop on a proof-qualified accelerator CPU fallback without changing observable behavior

## Approach and alternatives

Derive a narrow typed HIR certificate and route only the certified positive-bound case to the existing outlined CPU counted loop

- No alternative selected yet; record any material tradeoff before implementation.

## Scope and documentation

Identify affected files, contracts and documentation before implementation.

## Verification

- Full runtime baseline and after table, equal outputs, stalled and observable controls, LLVM verification, runtime startup verdict, forced on-device equality and repository gates

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-26T15:39:29+01:00 — Plan created before implementation.
# Accelerator CPU fallback proof boundary

2026-12-26 Europe/Amsterdam (+01:00), base e8470a3a5. This read-only investigation extends the parent plan 2026-12-26-151414-loop-proof-fallback-and-feedback. The same-envelope IR splice in 2026-12-26-142705-pe6-and-compiler-measurement is the pre-build A/B.

- The accelerated wrapper's counted lane resets the counter, uses the descriptor's stable bound, calls the original guarded body, stops on missing progress, publishes the bound on completion, and invalidates resident device state. Wrapper, threshold, region, GPU and probe paths must retain these effects. Keep the existing implementation as the negative-control lane.
- The plain twin reaches internal PerFieldPhi lowering at `emit_internal_fold_txn` → `emit_countable_loop_wrapped`. Reuse the counted machinery for an outlined CPU batch called only from the fallback branch, with isolated function state, original float licence, and explicit continuation/invalidation. The existing emitter assumes signed i64 comparison, unit progression, and transaction function ownership. Start with matching types or explicitly model all differing semantics. Do not copy the loop.
- The finalized HIR descriptor proves the matching direction, bound, and stable bound effects. It does not certify exactly one executed update, a guard whose residual is invariant, or observability of the induction slot. Transition graph increments detect a matching statement, and accelerator eligibility detects a positive magnitude; neither is a unit-step proof. Do not treat either as proof to remove the existing guard/progress checks.
- A conservative first certificate can admit an exact single `i = i + 1` on every continuing path, with no following uses of the update (start from a straight-line body ending in the counter assignment and optional bare `term` under postcondition `true`). Require the bound expression and signed lane type to agree with the existing comparator and exclude narrowed/wrapping ranges until separately proven. Use typed identity to exclude local shadowing and require observable/deferred/check/watchdog semantics to be absent on this lane. Keep beginprogram's flag retirement on the existing path.
- Permit typed numeric local calculations and direct, ordinary flat-array element writes, so a complete pass can still update all designed outputs. Use the existing effect summary and actual storage roots to exclude calls or aliases that could mutate the counter, change residual guard inputs, observe unpublished counter values, or expose pinned storage. A structural HIR allowlist is evidence for admitted shapes, not a bypass for effects the flow analysis has not represented. Keep the old path for escaped, volatile, published or otherwise unproven storage and asynchronous/threaded observations. The residual guard must either be proven true at wrapper entry or evaluated after the existing zero seed; its inputs must remain stable for the batch, and it must be effect free. If false, preserve the existing stalled zero result and one invalidation.
- Counter/bound comparisons and publication need identical zero-trip behavior. In particular for nonpositive signed bounds the existing completion path can publish the negative bound even though the body did not run; a generic counted consumer that leaves zero would be wrong on that input. Use a typed completion adaptor or decline where its equivalence cannot be proved.
- Falsification: a stall, counter publication, guard transition, negative/zero bound mismatch, observable operation reordered or lost, a different device/probe handoff, or no matched-output linked speedup. Controls must show which lane really ran. Test a second geometry and verify both emitted and linked IR. Positive gates should observe one selected batch and one preserved fallback.

## Lowest-risk lowering arrangement

In the first slice, route negative or zero bounds directly to the existing lane. For positive bounds, test the original precondition once after the zero seed; evaluating the exact expression means no AST-to-HIR residual reconstruction and no short-circuit rewrite. The typed proof only needs to establish that removing later tests is equivalent (exactly one matching `i < bound` conjunct, every other conjunct effect-free, counter-independent, and unaffected by body writes). False entry guard keeps the existing zero + invalidate result. Making eligibility and body alignment an explicit HIR descriptor avoids selecting with backend AST pattern matches. The preliminary HIR alias layer registers global generation zero as `Unknown, escaped: false`; never treat that initial record as a proof of whole-program nonescape. Address taking in initializers and mutation through externally accessible or volatile storage must be covered by an actual use/visibility check.

Existing helper `emit_internal_fold_txn` owns the function header, parameters, terminator and lowerer's loop setup. Parameterize it for an outlined accel CPU-only batch, or extract its body setup as a shared routine. Do not route the wrapper's region boundary through the regular internal-fold transaction set. The counted emitter ignores bare `term`, but that is equivalent only if the HIR terminator is the last statement, the post is literally true, and no function-level cleanup/observable effect is bypassed. Check actual `FuncContext::begin_function` scoping because the new helper and original single-item/probe bodies will be emitted in the same module.

## Verification controls to attach after implementation

- Keep the existing PE-3 census and manual narrow-counter wrapper tests, since those protect the guarded batch and mixed-width lanes. In `tests/proof_census.rs`, the current nbody assertion expects both wrappers to invoke their single-item body. With the new proof, only the step wrapper is eligible for the new path. Assert canonical census consumption for both old lanes, plus a separate positive observation for the newly selected proof consumer. If runtime guards still reach the old step lane, do not assert the direct call is absent from the entire wrapper.
- Fixtures: an otherwise equivalent accelerator body with two counter writes (unit-step followed by reset) must decline. An extra guard indexed with the counter or a guard-read global written by the body must also decline. Use IR/proof-census verification plus terminating runtime fixtures where semantics permit, because a deliberately stalled reactive program can keep redispatching by design. A volatile counter (or validated address exposure) must preserve old emission, and a negative signed runtime bound reaches the old zero-trip publication.
- Qualify CPU performance at BODYCOUNT=2048, BOUND=50000 and second useful geometry against the same source with accel removed and the matching C program. Use a short correctness sample crossing a printed output boundary, then matched checksums at all timed geometries. Verify the register-induction loop in emitted IR and, after LTO, confirm the absence of the old per-item control traffic. Existing unaffected GPU probe results are inadequate for a claim that the actual GPU lane still completes, so execute at least one forced on-device mixed-lane fixture at real geometry and compare host-read output; preserve startup probe activity as a separate observation.

## 2026-12-26 measured baseline

Clean release build completed in 4m 56s at `e8470a3a5`, with existing warnings. The default `bash benchmarks/build_and_bench.sh --runtime` completed with exit 0. Bridge Node/koffi is explicitly unavailable. Times are mean user CPU for five runs. Exact geometry, flags, and system/wall measurements are recorded in the complete local log `fallback-runtime-baseline.log`. The accelerator row alone does not establish which runtime lane was selected.

```text
╔═══════════════════════════╦════════════╦════════════╦══════════╦════════╦═══════════╗
║ Benchmark                 ║ Briev      ║ C          ║ Ratio    ║ Winner ║ Correct   ║
╠═══════════════════════════╬════════════╬════════════╬══════════╬════════╬═══════════╣
║ ring_buffer               ║ 0.074183s  ║ 0.088638s  ║ 0.8369x  ║ Briev  ║ MATCH     ║
║ float_math                ║ 0.054539s  ║ 0.091976s  ║ 0.5929x  ║ Briev  ║ MATCH     ║
║ float_math_nonzero        ║ 0.187629s  ║ 0.188252s  ║ 0.9966x  ║ Briev  ║ MATCH     ║
║ sparse_dispatch           ║ 0.062916s  ║ 0.053229s  ║ 1.1819x  ║ C      ║ MATCH     ║
║ print_loop                ║ 0.033492s  ║ 0.054720s  ║ 0.6120x  ║ Briev  ║ MATCH     ║
║ nbody_newton              ║ 5.280217s  ║ 7.395821s  ║ 0.7139x  ║ Briev  ║ MATCH     ║
║ nbody_newton_accel        ║ 0.907160s  ║ 0.105660s  ║ 8.5855x  ║ C      ║ MATCH     ║
║ nbody_sqrt                ║ 2.566941s  ║ 3.347072s  ║ 0.7669x  ║ Briev  ║ MATCH     ║
║ nbody_sqrt_idio           ║ 1.929704s  ║ 2.132898s  ║ 0.9047x  ║ Briev  ║ MATCH     ║
║ fasta                     ║ 0.230399s  ║ 0.321602s  ║ 0.7164x  ║ Briev  ║ MATCH     ║
║ fannkuch_redux            ║ 0.061199s  ║ 0.062003s  ║ 0.9870x  ║ Briev  ║ MATCH     ║
║ mandelbrot                ║ 0.772836s  ║ 0.700950s  ║ 1.1025x  ║ C      ║ MATCH     ║
║ kalman_filter_runtime     ║ 0.460999s  ║ 0.519500s  ║ 0.8873x  ║ Briev  ║ MATCH     ║
║ knucleotide               ║ 0.215585s  ║ 0.209486s  ║ 1.0291x  ║ C      ║ MATCH     ║
║ cancel_math               ║ 0.047386s  ║ 0.057273s  ║ 0.8273x  ║ Briev  ║ MATCH     ║
║ bit_clear                 ║            ║            ║          ║ correctness-only ║ MATCH     ║
║ queue_drain               ║ 0.084375s  ║ 0.072215s  ║ 1.1683x  ║ C      ║ MATCH     ║
║ queue_drain_sym           ║ 0.029020s  ║ 0.059141s  ║ 0.4907x  ║ Briev  ║ MATCH     ║
║ queue_drain_idio          ║ 0.196089s  ║ -          ║ N/A      ║ native ║ PASS      ║
║ stack_push_pop            ║ 0.081042s  ║ 0.063868s  ║ 1.2688x  ║ C      ║ MATCH     ║
║ interval_step             ║ 0.068435s  ║ 0.066728s  ║ 1.0255x  ║ C      ║ MATCH     ║
║ telemetry_stream          ║ 0.155299s  ║ 0.193353s  ║ 0.8031x  ║ Briev  ║ MATCH     ║
║ pid_control               ║ 0.360011s  ║ 0.349565s  ║ 1.0298x  ║ C      ║ MATCH     ║
║ matrix_pipeline           ║ 0.299649s  ║ 0.279439s  ║ 1.0723x  ║ C      ║ MATCH     ║
║ accumulator_flush         ║ 0.091243s  ║ 0.147123s  ║ 0.6201x  ║ Briev  ║ MATCH     ║
║ sweep_sparse              ║ 0.185831s  ║ 0.168900s  ║ 1.1002x  ║ C      ║ MATCH     ║
║ sweep_mid                 ║ 0.168796s  ║ 0.196020s  ║ 0.8611x  ║ Briev  ║ MATCH     ║
║ sweep_dense               ║ 0.363566s  ║ 0.380173s  ║ 0.9563x  ║ Briev  ║ MATCH     ║
║ sweep_arr                 ║ 0.366892s  ║ 0.378882s  ║ 0.9683x  ║ Briev  ║ MATCH     ║
║ series_converge           ║            ║            ║          ║ correctness-only ║ MATCH     ║
║ global_lifetime           ║ 0.064683s  ║ 0.072444s  ║ 0.8928x  ║ Briev  ║ MATCH     ║
║ deep_recursion            ║            ║            ║          ║ correctness-only ║ MATCH     ║
║ arena_churn               ║ 0.041400s  ║ 0.059713s  ║ 0.6933x  ║ Briev  ║ MATCH     ║
║ linked_list               ║ 1.875844s  ║ 1.869015s  ║ 1.0036x  ║ C      ║ MATCH     ║
║ hash_ops                  ║ 0.759065s  ║ 0.693292s  ║ 1.0948x  ║ C      ║ MATCH     ║
║ hash_ops_idio             ║ 0.709644s  ║ 0.692996s  ║ 1.0240x  ║ C      ║ MATCH     ║
║ enemy_swarm               ║ 0.114647s  ║ 0.132437s  ║ 0.8656x  ║ Briev  ║ MATCH     ║
║ recommender               ║ 0.014292s  ║ 0.013515s  ║ 1.0575x  ║ C      ║ MATCH     ║
║ ws_frame                  ║ 0.070207s  ║ 0.068256s  ║ 1.0285x  ║ C      ║ MATCH     ║
║ fsm_dispatch              ║ 0.179975s  ║ 0.187932s  ║ 0.9576x  ║ Briev  ║ MATCH     ║
║ arena_bump                ║ 0.365052s  ║ 0.178276s  ║ 2.0476x  ║ C      ║ MATCH     ║
║ spsc_ring                 ║ 0.191851s  ║ 0.076668s  ║ 2.5023x  ║ C      ║ MATCH     ║
║ bridge_glue               ║            ║            ║          ║ bridge ║ PASS      ║
║ bridge_multi              ║            ║            ║          ║ bridge ║ UNAVAILABLE ║
╚═══════════════════════════╩════════════╩════════════╩══════════╩════════╩═══════════╝
```

## 2026-12-26 probes and implementation sequence

- Default startup, at `BODYCOUNT=2048 BOUND=50`, printed `36038376`. Both Vulkan probe comparisons passed and both performance verdicts were zero. The measured default lane is CPU on this host. The baseline executable built with `--accel=force --deny-accel-cpu-fallback` printed the same value and produced 51 dispatch timing records. This qualifies the baseline at that geometry. Repeat both runs on the optimized build.
- In the baseline emitted IR, the guarded single-item step body uses a branch to `unreachable` on a false precondition. A failed one-time guard check must take the original lane, retaining its checked behavior. Do not repair or reinterpret the existing contract check in this optimization.
- The compiler still issued Proven descriptor claims for both nbody nodes after adding a second counter write, `i = 0;`, immediately after `i = i + 1;`. This is a compilation/census control. The existing progress check has a real role and a transformation that blindly consumes descriptor parity can change a stalled transaction into successful completion.
- A `vol let i` fixture also still obtained both descriptor claims. The generated LLVM contained zero volatile load/store instructions for that fixture at this baseline. This experiment establishes that the descriptor does not reject the declared storage constraint. The optimized lane must refuse it independent of the current emission. The generic volatile-lowering question is outside this optimization.
- The typed fact builder's per-callable summaries and generation-zero global alias registration cannot settle whole-program nonescape. The expression walker `walk_program_expressions` covers callable contracts/bodies and global, const and init roots, but does not walk arbitrary AST-only surfaces. Raw or opaque writers, observable declarations, parallel execution contexts and indexed accesses without a known storage root cannot qualify merely because the local body's write set lists ordinary globals.

Land in two separately testable steps.

1. Add an exact induction certificate beside the HIR loop descriptor and keep its existing shape API. Resolve the declared counter and bound by HIR identity, prove one executed unit update, and identify the complete source guard. Reject shadowing, extra counter writes, early completion, unhandled statements, observable declarations and dynamic storage. Introduce the body and guard stability proof using existing HIR effects, then add a conservative exposure check that accounts for external writers, address escape and concurrent contexts. For a first ndarray case, require direct numeric aggregate accesses with a known storage root and either a proved bound that fits the array or an equivalent runtime gate for the optimized branch. Require a positive witness using an ordinary declared-bound fixture. Mutate the same fixture once per counter, guard, effect, visibility, and bounds defeat and show each proof fails with its own reason. Keep the existing guarded CPU batch for those inputs.
2. Parameterize the regular internal PerFieldPhi emitter with an outlined CPU helper target and an explicit caller-owned continuation. In the accelerator wrapper, select that helper only for a matching signed field width, a positive bound and a true original guard after zero seed. When either runtime test fails, start the original CPU lane. Preserve the region boundary, one resident invalidation, and original single-item helper for startup probes. Verify that only the eligible helper uses the shared emitter and ends with the original counter value. Apply the controls above, run a second geometry, append the complete matched after table, and run the project's applicable gates.

The optimization did not enter implementation in this slice. First settle the HIR proof together with a test that would reject the incorrect use of the current descriptor. The earlier saved IR splice remains the pre-build causal experiment.

## 2026-12-26T16:11:16+01:00 — Exact progress witness

Start with a typed HIR witness for a single explicit tail increment of a named, ordinary signed scalar global. Require the increase on any normally completing firing. Begin with a narrow straight-line prefix of pure scalar local bindings, reject all other writes and observable or shadowed bindings, and accept a final bare term only under a literal true postcondition. Proof must be tied to the callable, global declaration and increment statement IDs. Cover exact increment and commuted operands, reset, additional write, non-unit step, volatile storage, and shadowing. A surplus or observable operation being accepted falsifies this first witness.

Keep the guard, array bounds, whole-program exposure, and backend decisions for later slices. Add the contract to the existing architecture ledger. Use an actual focused unit test, quick gate, conformance complement, build, and the changed directory validation. No runtime lowering changes in this slice.

The producer is `src/hir/loop_descriptor.rs` and the witness is carried only by a proven, parity-matched increasing descriptor. The first accepted prefix uses only local `Int` bindings initialized by a literal. Completion also allows the update as the last statement. The witness licenses no lowering on its own. Final evidence is local beside the worktree in `unit-progress-focused.log`, `unit-progress-quick.log`, `unit-progress-conformance.log`, `unit-progress-build.log`, and `unit-progress-praetor-*.log`. The two-step design above remains the follow-up for guards, arrays, storage, and a consumer.

## 2026-12-26 — Narrow residual-guard producer

At `ef9edab7d`, add a producer-only witness on parity-matched increasing
loops. Accept exactly one typed `global_counter < positive_int_literal`
comparison, with all other conjunction leaves being Boolean literals or
unambiguous ordinary Boolean global reads. False is stable too and still
requires the original entry guard to be evaluated. Decline `beginprogram`,
nonliteral bounds, arbitrary operators and known or unknown writes that may
alter a residual input. The witness describes local preservation against
this callable's complete modeled effects. External observers, alias exposure,
concurrency, target width and actual lowering all require separate evidence.
Keep the existing emitter untouched. The broader residual expression grammar
was rejected because effect summaries do not establish totality for every
operator and the begin flag is changed by generated completion code.

Require one positive fixture and mutations for writes, volatile storage,
`beginprogram`, additional comparisons, unsupported calls/operators and
nonpositive bounds. Run focused loop-descriptor tests, the quick gate,
complementary conformance, Cargo build and HIR Praetor validation. Record
logs beside the isolated worktree. There is no runtime speedup claimed.

The revision-bound descriptor now carries a producer-only witness. It
records the full guard, its single bound comparison and the sorted input
identities. Direct writes to a guard input and unsupported operations defeat
the witness even where the old canonical loop shape still succeeds. The final
focused log is `stable-residual-focused-final.log`; project logs use
`stable-residual-quick.log`, `stable-residual-build.log` and
`stable-residual-conformance.log`. Free GLM returned an output-limit status
without a review result. No runtime or device change is part of this slice.
