---
schema: "codex-work-plan/v1"
created_at: "2026-12-26T15:53:04+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "88737df586e4a7324b3c74edef6642b4b1c9a3ab"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-24-102621-proof-efficiency-programme.md", "docs/plans/2026-12-26-151414-loop-proof-fallback-and-feedback.md"]
---

# Briev native readiness and proof roadmap — 26 December 2026

## Purpose

Capture the native readiness evidence at 88737df58 and order the remaining correctness, HIR, runtime and build work.

## Approach and alternatives

Separate upstream, local commits, isolated tests and experiments. Preserve the earlier records and identify the tests that can overturn each proposed optimization.

- A rolling status page is easy to discover but loses which revision produced a result. Link this dated snapshot from the plan index instead.

## Scope and documentation

This assessment and its plan index entry only. Compiler contracts, rationale comments and architecture remain unchanged.

## Verification

- Check all new links, reconcile every runtime row against the archived table, verify commit references and inspect the staged diff.

## Readiness decision

Finish verifier return coverage and the HIR loop certificate in parallel. Keep
contract-derived call results out of default optimization until their dependencies
are discharged. Keep the existing accelerator fallback whenever the compiler
cannot prove that batching preserves the program's observations.

At the snapshot, GitHub had zero open issues or pull requests. Remote main was
`b29697ba7`. Local main was 12 commits ahead with no upstream-only commits.
The counts exclude this report and concurrent uncommitted changes. The
[bug ledger](../../BUGS.md) still records compiler defects. Its December 23
triage included 12 unverified findings, several requiring device access.
Recheck individual entries before counting them as current defects. For example,
the even-pass XOR concern predates the positional checksum in
[ws_frame](../../benchmarks/ws_frame.bv) at `387100063`.

## What the verifier can establish

The [committed reproductions](../../tests/pe6_verify_return_coverage.rs) at
`e8470a3a5` show why a proof of initialization, preservation and loop exit is
insufficient. A function promising a nonnegative result can return −1 before
the loop or at iteration 3. Both paths bypass the normal loop exit. The
verifier must check returned states against the callable's postcondition
and continuing states against the induction obligations.

The isolated draft based on that revision passed all nine focused tests on
December 26, including inferred invariants, valid returns, condition tables
and nested transaction gates. Two of three additional controls passed.
The draft respected a prefix assignment after initialization and stopped
reusing a precondition after a parameter write. The remaining failure can be
recreated with this input.

```briev
defn weak(n: Int) [n >= 0 && n <= 10][term >= 0] -> Int {
    let acc: Int = 0;
    foreach i [i <= n] in 0..n {
        when acc == 1 { term -1; };
    };
    term 0;
};
```

The invariant admits `acc == 1`. Every execution starts with zero and
leaves it unchanged. The draft reported a violation. Prove the stronger
fact or return an inconclusive verdict. Reserve a hard violation for a
reachable counterexample. Promote the three supplemental controls into the
suite before integration. Keep unmodelled transaction retries conservative.
These 11 passes and one failure describe a draft, with no full gate claimed.

There is a second, independent trust boundary. In the
[call-result experiment](2026-12-26-142705-pe6-and-compiler-measurement.md),
`relay()` was marked proven using the declared interval of a failing callee.
The default build printed 9 despite the interval [1, 7]. Start with proved
call-free bodies or discharge each typed callee dependency before publishing
a result fact. Preserve 9 in the default-build control. A verified build
must continue to reject the invalid callee.

A separate guarded-binding shadowing probe passed source checking and
failed LLVM dominance verification. A branch-local definition of `%t8`
reached a return outside its dominance region. Capture a minimal regression
before changing emission. Also trace the `vol` counter probe that emitted no
volatile operations. Establish which accesses should survive at the language
boundary before diagnosing a general lowering defect.

## HIR coverage and limits

The [programme](2026-12-24-102621-proof-efficiency-programme.md) and
[architecture inventory](../architecture/proof-efficiency-inventory.md)
describe the long-term design. These are milestones within each package.

| Package | Evidence and remaining work |
|---|---|
| PE-0 / PE-1 | Initial census and typed facts exist. Record identity, version and provenance at every new consumer. |
| PE-2 | Effect and alias summaries exist. Unknown global exposure still blocks whole-program nonescape claims. |
| PE-3 | Loop descriptors describe progress direction and stable bounds. Prove exact progress separately. |
| PE-4 | Region-frame inheritance and explicit-free consumers landed. Profile remaining allocation costs. |
| PE-5 | Range-driven guard elimination, division/remainder simplification and private slot narrowing landed upstream. The isolated division width experiment produced byte-identical linked code, so park that rewrite. |
| PE-6 | Return coverage and callee provenance block general call-result publication. |
| PE-7 | Extend guard and partition lowering where path facts remain valid after writes. |
| PE-8 | Establish lane equivalence, residency and transfer legality before choosing by cost. |
| PE-9 | Check claims at the point of use and report missed opportunities with positive coverage floors. |

Prior art remains relevant. The inventory credits Rattle for checking
transformation claims, Goose for value-bound facts and loop structure,
Vx for separating transfer legality from cost, and Plush for stable resolution
with a guarded fallback. The [Blood plan](2026-12-26-blood-adoption-plan.md)
covers a parallel testing effort. P1–P4 have local commits for process,
budgets, cache identity and reproducible property testing. P5's finite-state
library and fixture were uncommitted at the snapshot. P6 virtual time remains
planned. A bounded library verdict cannot certify arbitrary compiler rewrites.

## Runtime evidence

The [clean release sweep](2026-12-26-153929-accelerator-cpu-fallback-ssa.md)
at `e8470a3a5` recorded 44 rows, with 41 matches, two additional passes
and one unavailable bridge requiring Node koffi. Briev took less user CPU
time in 21 of 38 timed comparisons and C in 17. These are observations on
one host. Small differences need interleaved repetitions before prioritization.
The complete baseline follows. No emission change or after-run accompanies
this assessment. Refresh the baseline on the implementation revision and
append a matched after table to the implementing plan.

| Workload | Briev CPU | C CPU | Briev / C | Winner or category | Output |
|---|---:|---:|---:|---|---|
| ring_buffer | 0.074183s | 0.088638s | 0.8369x | Briev | MATCH |
| float_math | 0.054539s | 0.091976s | 0.5929x | Briev | MATCH |
| float_math_nonzero | 0.187629s | 0.188252s | 0.9966x | Briev | MATCH |
| sparse_dispatch | 0.062916s | 0.053229s | 1.1819x | C | MATCH |
| print_loop | 0.033492s | 0.054720s | 0.6120x | Briev | MATCH |
| nbody_newton | 5.280217s | 7.395821s | 0.7139x | Briev | MATCH |
| nbody_newton_accel | 0.907160s | 0.105660s | 8.5855x | C | MATCH |
| nbody_sqrt | 2.566941s | 3.347072s | 0.7669x | Briev | MATCH |
| nbody_sqrt_idio | 1.929704s | 2.132898s | 0.9047x | Briev | MATCH |
| fasta | 0.230399s | 0.321602s | 0.7164x | Briev | MATCH |
| fannkuch_redux | 0.061199s | 0.062003s | 0.9870x | Briev | MATCH |
| mandelbrot | 0.772836s | 0.700950s | 1.1025x | C | MATCH |
| kalman_filter_runtime | 0.460999s | 0.519500s | 0.8873x | Briev | MATCH |
| knucleotide | 0.215585s | 0.209486s | 1.0291x | C | MATCH |
| cancel_math | 0.047386s | 0.057273s | 0.8273x | Briev | MATCH |
| bit_clear |  |  |  | correctness-only | MATCH |
| queue_drain | 0.084375s | 0.072215s | 1.1683x | C | MATCH |
| queue_drain_sym | 0.029020s | 0.059141s | 0.4907x | Briev | MATCH |
| queue_drain_idio | 0.196089s | - | N/A | native | PASS |
| stack_push_pop | 0.081042s | 0.063868s | 1.2688x | C | MATCH |
| interval_step | 0.068435s | 0.066728s | 1.0255x | C | MATCH |
| telemetry_stream | 0.155299s | 0.193353s | 0.8031x | Briev | MATCH |
| pid_control | 0.360011s | 0.349565s | 1.0298x | C | MATCH |
| matrix_pipeline | 0.299649s | 0.279439s | 1.0723x | C | MATCH |
| accumulator_flush | 0.091243s | 0.147123s | 0.6201x | Briev | MATCH |
| sweep_sparse | 0.185831s | 0.168900s | 1.1002x | C | MATCH |
| sweep_mid | 0.168796s | 0.196020s | 0.8611x | Briev | MATCH |
| sweep_dense | 0.363566s | 0.380173s | 0.9563x | Briev | MATCH |
| sweep_arr | 0.366892s | 0.378882s | 0.9683x | Briev | MATCH |
| series_converge |  |  |  | correctness-only | MATCH |
| global_lifetime | 0.064683s | 0.072444s | 0.8928x | Briev | MATCH |
| deep_recursion |  |  |  | correctness-only | MATCH |
| arena_churn | 0.041400s | 0.059713s | 0.6933x | Briev | MATCH |
| linked_list | 1.875844s | 1.869015s | 1.0036x | C | MATCH |
| hash_ops | 0.759065s | 0.693292s | 1.0948x | C | MATCH |
| hash_ops_idio | 0.709644s | 0.692996s | 1.0240x | C | MATCH |
| enemy_swarm | 0.114647s | 0.132437s | 0.8656x | Briev | MATCH |
| recommender | 0.014292s | 0.013515s | 1.0575x | C | MATCH |
| ws_frame | 0.070207s | 0.068256s | 1.0285x | C | MATCH |
| fsm_dispatch | 0.179975s | 0.187932s | 0.9576x | Briev | MATCH |
| arena_bump | 0.365052s | 0.178276s | 2.0476x | C | MATCH |
| spsc_ring | 0.191851s | 0.076668s | 2.5023x | C | MATCH |
| bridge_glue |  |  |  | bridge | PASS |
| bridge_multi |  |  |  | bridge | UNAVAILABLE |

### Why the CPU fallback comes first

With 2,048 bodies and 50,000 steps, the regular sweep measured 0.907160 s
against C's 0.105660 s. In a separate five-run alternating
[linked IR experiment](2026-12-26-142705-pe6-and-compiler-measurement.md),
replacing only the CPU loop inside the dispatch wrapper reduced user CPU
time from 0.901788 s to 0.171803 s (5.25×). The output matched at both
tested bounds. This estimates the value of the transformation. It does
not measure a shipped compiler improvement or GPU throughput.

At 50 steps the default CPU and forced Vulkan baseline both printed
36038376. Repeat on the changed compiler and a second geometry. The
existing descriptor survived both an extra counter reset and a volatile
counter declaration. A blind rewrite could turn a stalled transaction
into a completed one. A negative bound can also be published after zero
iterations. Preserve those semantics, guard evaluation, region lifetime
and device invalidation even when the optimized path is declined.

## Development feedback

The [latency study](2026-12-26-142705-pe6-and-compiler-measurement.md)
used a clean archive at `98953ef8b`, offline incremental debug builds,
two jobs and no wrapper on a shared host.

| Scenario | Time |
|---|---:|
| Fresh build | 185.2–186.9 s |
| Unchanged build | 0.22–0.58 s |
| CLI comment edit | 1.80 s |
| Analysis comment edit, median of three | 13.72 s |
| Analysis edit plus focused integration test | 19.57 s |
| Test-only edit plus execution | 3.78 s |
| Largest fresh unit, compiler library | 94.9 s |

Local commit `7373f9714` adds analysis-edit measurement and preserves
the CLI scenario. The [isolated checks](2026-12-26-151414-loop-proof-fallback-and-feedback.md)
passed 113 Python tests, 5,019 quick tests and one conformance test.
That evidence covers the tooling change alone. Compare rebuilds separately
from Briev execution and linker time before claiming any savings.

## Next ten workstreams

Begin independent investigations in parallel. Give each implementation a
dated plan and an isolated change set. Preserve source-level guards and
observable effects. Never select a transformation by workload name.

| Order | Work | Evidence required to finish |
|---|---|---|
| 1 | Finish verifier coverage | All 12 controls pass, including real violations and the unreachable counterexample. Demonstrate a missed early return fails the gate. |
| 2 | Track interprocedural proof dependencies | After 1, accept a proved chain and refuse invalid or unresolved dependencies. Check default output and verified rejection. |
| 3 | Repair native dominance | Reproduce the shadowing failure, verify LLVM before and after optimization and compare both branches with the interpreter. |
| 4 | Certify counted loops in HIR | Require matching typed identities and widths, one unit update per continuation, stable guards, valid array bounds and no observable intermediate storage. Reject resets, shadowing, escape and pinned state. |
| 5 | Reuse the counted CPU emitter | Depends on 4. Exercise both lanes, stalled and nonpositive cases, linked timings, full before/after sweep and forced device parity. Reject any output difference or absence of repeatable benefit. |
| 6 | Profile allocation and collection costs | Compare generated code and allocation counts across independent workloads. Reject lifetime changes without escape evidence or linked benefit. |
| 7 | Investigate memory ordering | Trace synchronization, aliasing and representation separately. Preserve ordering, validate concurrent behaviour and reject speedups dependent on weaker semantics. |
| 8 | Reduce rebuild latency | Profile library invalidation, linking and test binaries. Compare repeated analysis edits alongside clean and unchanged controls. Reject stale reuse or gains confined to CLI edits. |
| 9 | Continue Blood P5 and P6 | Coordinate with the active owner. Verify witness replay, bounded exhaustion and inconclusive outcomes before deterministic clock tests. |
| 10 | Reconcile and qualify | Refresh the bug ledger and upstream, preserve concurrent work, validate the combined revision and record unavailable hardware explicitly. Run the full gate before pushing shared analysis. |

Keep [Rubedo qualification](2026-12-21-185649-rubedo-inference-qualification.md)
as a separate application test. Recheck multi-prompt logits, CPU and mixed
device execution, first-token latency and sustained throughput on pinned
revisions. This snapshot includes no fresh Rubedo inference run.

## Change history

- 2026-12-26T15:53:04+01:00 — Created the assessment plan at `88737df58`.
- 2026-12-26 — Recorded the evidence and dependencies. Reconciled the
  previously omitted `sparse_dispatch` comparison (1.1819×) in the full table.
  The implementation workstreams remain open.

## 2026-12-26T17:23:21+01:00 — Blood performance follow-up

Timezone is Europe/Amsterdam. This amendment extends workstreams 6 and 8.
Blood P5 and P6 are recorded in the adoption plan. The performance work
below is prospective and requires its own baselines before implementation.
[Blood adoption record](2026-12-26-blood-adoption-plan.md)

### Workstream 8a — Reuse checked Briev work across edits

Start with a resident compiler session on one representative multi-module
Briev project. Measure how much work a private body edit repeats in
resolution, typing and proof checking. Recompute the edited body and its
obligations. Reuse dependent results only when their recorded premises
still hold, including an unchanged resolved interface and any observed
body, macro or proof dependencies. Begin with the existing session-scoped
HIR design. Consider persistent semantic caching after measuring the
session and its memory cost.
[Briev incremental HIR design](../architecture/incremental-compilation.md) ·
[Blood resident query cache at ba9c35b](https://github.com/anomalyco/blood/blob/ba9c35bb9e3e3d6dbcdc4bcb030f88851f117a48/compiler/query/cache/resident.blood)

Measure clean and repeated edit-to-diagnostic times, checked bodies and
proof obligations, and peak memory. Compare diagnostics, proof verdicts
and emitted results with fresh builds. Exercise a private body edit,
an exported contract change, a newly available import candidate and a
changed compile-time input. Drop the approach if dependency changes
serve stale results or validation and bookkeeping erase the latency gain.

### Workstream 8b — Reuse native compilation units where LLVM dominates

Profile emission, LLVM optimization and linking before trying object
reuse. If they dominate, split an independently reusable part of a large
Briev application and key the artifact on the emitted unit, toolchain,
target and flags. Compare edit-to-executable time with the existing
whole-program LTO pipeline. Measure clean build time, final link time,
binary size and linked runtime on the same inputs. Include a cross-unit
edit that changes an interface or invalidates an optimization assumption.
Reject the approach if it costs runtime performance or produces no
repeatable end-to-end rebuild gain. Keep whole-program LTO available
throughout the experiment.
[Blood object cache at ba9c35b](https://github.com/anomalyco/blood/blob/ba9c35bb9e3e3d6dbcdc4bcb030f88851f117a48/compiler/emit/cc/objcache.blood)

### Workstream 8c — Profile Cargo rebuilds of the compiler

Keep a separate Rust edit-to-test baseline. The archived analysis-module
edit took a median of 13.72 s. Profile rustc and linking, and compare
clean, unchanged, CLI-only, analysis-edit and test-only runs before
proposing crate boundaries or build configuration changes. Require a
repeatable improvement on representative analysis edits. The HIR and
object reuse experiments measure the compilation of Briev source.
[Cargo baseline and methodology](2026-12-26-142705-pe6-and-compiler-measurement.md)

### Workstream 6 — Test the proof for arena allocation reuse

Borrow Blood's refusal tests for calls that can retain or access
arena-backed storage. First measure allocation count, linked runtime and
peak memory on `arena_bump` and an independent workload. If allocation
overhead accounts for the gap, extend Briev's existing lifetime analysis
with caller-checked facts about which arguments may escape or be
retained. Test a nonescaping call, an indirect or opaque call and a
callee edit that invalidates a prior assumption. Preserve ownership,
aliasing and observable storage behavior. Require a linked improvement
with matching output before adopting the change. The measured CPU
fallback opportunity remains on workstream 5.
[Blood arena controls at ba9c35b](https://github.com/anomalyco/blood/blob/ba9c35bb9e3e3d6dbcdc4bcb030f88851f117a48/compiler/own/arena_lift_tests.blood)
