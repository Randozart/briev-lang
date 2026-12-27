---
schema: "codex-work-plan/v1"
created_at: "2026-12-27T16:02:23+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "7f89fea4c73d2ed04ca35fe30c6f5da84e072b5e"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-27-152006-parallel-hir-evidence-and-compiler-cost.md"]
---

# Stop repeated LLVM parsing and measure ownership propagation

## Purpose

Reduce compilation work while preserving every observable result, diagnostic and proof decision. Start with the AssemBLOCK width replay recorded in `7f89fea4c`.

## Approach and alternatives

Attribute repeated reads, reproduce the responsible event sequence and compare a stream-aware reader against an independent oracle. Migrate to typed emission in verified increments. Measure ownership propagation separately.

- Going straight to typed emission removes the intermediate reader sooner but changes many producers before the first divergent lookup can be identified. Skip the intermediate change if the measured replay can be eliminated directly in one verified producer.

## Scope and documentation

Roadmap F1, C2, C5 and H4. Keep syntax work independent. Preserve width isolation, proof provenance, existing rationale comments and layout freedom.

## Decision and starting evidence

**First deliverable** — a small ordinary Briev program that recreates the expensive sequence of output changes, a trace explaining the repeated bytes and a failing regression test. Start by measuring where the reader moves backwards. Defer a backend-wide conversion until we know which producer or stream is responsible.

The [measurement record](2026-12-27-152006-parallel-hir-evidence-and-compiler-cost.md) contains the source protocol, controls and saved application checksum. The following counts are observations from that experiment. The candidate column is intentionally open.

| Work on retained AssemBLOCK input | Recorded | Candidate |
|---|---:|---|
| LLVM returned | 29,839,959 bytes | Pending |
| Complete bytes parsed | 18,999,647,004 | Pending |
| Parsed / returned | 636.7× | Pending |
| Harvest calls / starts at zero / shrinks | 157,153 / 1,868 / 1,795 | Pending |
| Recognized definitions including repeats | 360,446,305 | Pending |
| Final textual SSA assignments / functions | 464,932 / 2,097 | Pending |
| Ownership roots / unions | 2,030 / 316,955,775 | Pending |
| Unions changing the destination | 43,557,771 | Pending |
| Source pages presented | 13,708,683,564 | Pending |
| Pending extensions / enqueued nodes | 76,344,604 / 82,016,059 | Pending |

The earlier backend and analysis times around 207 and 107 seconds came from a loaded machine. Neither is a controlled baseline. The small 1/32/128-definition series added 42,265 parsed bytes for 42,271 more output bytes. Keep it as a counterexample to a universal quadratic claim. The 637× ratio does not predict the speedup. Temporary text and discarded code contribute to the numerator.

## Parallel assignments

Use isolated changes against the same source revision. Prefer free workers for bounded implementation and independent review. Give each worker a single deliverable and the required negative control. The integrator owns shared interfaces, evidence and merges. No two workers edit the same emitter concurrently.

| Lane | Can start | Assignment and handoff |
|---|---|---|
| 1 · Attribution | Now | Trace reader transitions in diagnostic mode, minimize the costly workload and give lane 2 a byte breakdown by reason and call site. |
| 2 · Incremental emission | Design now, change after 1, 4 and 8 | Implement the smallest verified stream or body boundary fix. Own scanner state and lifecycle. |
| 3 · Typed results | Inventory now, migrate after 4 and 8 | Trace one producer through its consumers. Coordinate with 2 before changing shared code. Retire a reader only after proving coverage. |
| 4 · Independent verification | Now | Build a test-only oracle and mutations independently of the candidate. Validate both 2 and 3. |
| 5 · Ownership attribution | Now | Partition union and pending work by source size, outcome, root and phase. Supply reproducible sparse and dense inputs. |
| 6 · Solver | After 5 and 8 | Trial one measured change at a time against the unchanged solver. Land separately from LLVM changes. |
| 7 · Contract provenance | Independent | Continue [T1 and T5](../ROADMAP.md#iv-semantic-transparency) in a separate branch. Keep parser, HIR and formatter changes out of the timed pair. |
| 8 · Qualification | First | Freeze inputs and collect the baseline. Reserve exclusive machine time for both arms. Repeat after each candidate and the combined revision. |

Run read-only investigations and test design together. Pause competing builds, benchmarks and model inference for timing. The first merge contains attribution and the disproof tests. Next qualify the width fix alone. Either the typed migration or solver can follow independently. Rebase and repeat the comparison if a shared input changes.

## 1. Locate the replay

[Width queries](../../src/backend/llvm/mod.rs) pass the current text and a cursor from [FunctionContext](../../src/backend/llvm/context.rs) to [HarvestState](../../src/ir_verify.rs). A shorter buffer restarts reading at zero. Crossing a `define` advances the width epoch and clears facts. A saved function context can restore an older cursor. A [temporary emission](../../src/backend/llvm/emit_stmt.rs) can write a fragment before appending it to the parent. These mechanisms can interact. Their contribution is unknown.

1. Extend [opt-in counters](../../src/compiler_work.rs) with aggregate counts and bytes for first read, ordinary append, body change, context restore, stream change, truncation, replacement and speculative commit or discard. Track the prior complete-line offset, current length, stream generation, body identity and triggering site. Assign each consumed interval exactly once. Keep raw text and per-register traces out of normal builds.
2. On the small case, record byte intervals per stream generation. Separate bytes read twice from newly produced temporary text. Reconcile the sum against total parsed bytes and count events with no bytes. Compare traced and untraced artifacts. If attribution cannot reconcile the totals, correct the trace first.
3. Vary one dimension at a time. Hold the active function constant while growing the completed prefix, then hold the prefix constant while varying temporary fragments, nested emitters, closures, context restores and queries. Include both short and equal-length replacements. Reduce the application case until the same dominant event remains.
4. Reject prefix replay as the leading cause if that event does not revisit the same bytes or its cost stays flat as the prefix grows. Follow the measured cause instead. If unique fragments dominate, investigate duplicate generation or parser cost. If the hot operation is a single emitter, constrain the change to the general mechanism it uses.

## 2. Establish independent correctness before changing the reader

For short cases reconstruct the active function from the complete emitted prefix at every query. Use a test-side event log and expected typed definitions independent of the incremental cursor and width table. Track arguments, constants and explicit facts separately. Check available type, unknown result, defining function and register identity. Compare the old path and candidate with the oracle. Assemble and verify complete modules independently with LLVM. A valid final module alone cannot prove that a stale intermediate lookup never occurred.

| Test | Required behaviour | Deliberate disproof |
|---|---|---|
| Repeated text, partial instruction, split UTF-8 input at valid boundaries | Count each complete line once. Defer unfinished lines. | Advance over a partial line and observe a missing definition. |
| Two functions reuse the same register spelling with i32, i64 or ptr | Only the active definition is visible, including functions without an explicit reset call. | Retain a previous epoch and catch the first wrong lookup. |
| Parent, nested fragment, resume parent | Visible inputs survive. Discarded definitions cannot escape. | Share one cursor across streams and observe a missed parent or fragment definition. |
| Same-size replacement, shorter buffer, longer replacement, rewrite before cursor | Invalidate the affected suffix and its facts, including when a byte offset ceases to be a character boundary. | Treat length as identity and catch the stale result. |
| Speculation accepted, rejected and retried | Committed instructions contribute exactly once. Rejection restores both facts and progress. | Restore only one half and detect the disagreement. |
| Deliberate prefix replay with correct types | Work gate fails even when output agrees. | Restart at byte zero on every query. |

Require nonzero functions, queries, recognized definitions, transitions and negative cases for each applicable family. Record the expected failure and actual first divergence in the gate commit. Preserve the [existing width regressions](../../src/backend/llvm/tests.rs). If the old path disagrees with the independent reference, isolate a correctness bug in BUGS.md and qualify its fix separately before comparing speed.

## 3. Remove the measured replay

Choose the narrowest mechanism supported by lane 1. A proven function start in an append-only module can supply the initial read boundary. Consume the header so epoch invalidation still occurs. If buffer switching dominates, couple read progress to the output owner and retain register facts within the active function. Keep either mechanism local to LLVM emission.

- Use explicit owner lifetime and mutation information. An address, capacity, current length or register name alone cannot identify a stream. Reallocation can preserve a stream and an allocator can reuse an address.
- Keep the position at the last complete newline. An ordinary append reads only the new complete suffix. No-op queries consume zero bytes. Preserve the distinction between outside a function and inside a fragment of an existing body.
- Give nested emission an explicit parent view and local changes. On commit, either append and parse once in the parent or transfer validated deltas with the bytes. On discard, publish neither. Retire temporary state promptly.
- Invalidate on destructive edits. Replay from the nearest proven safe boundary with matching facts, or rebuild the active body conservatively. Never keep a cursor after losing the facts it represents. Avoid a full-prefix hash or reverse search on every query.

**Exit criterion.** On the append-only family, increasing the completed prefix cannot increase bytes revisited by later queries. Account separately for intentionally rebuilt regions. Require a material reduction in application parsing and repeatable end-to-end compile time improvement with identical artifacts. If the cheaper reader simply moves work into copying, hashing or allocation, reject it. Keep the former implementation available to tests until qualification, then retire redundant production paths.

## 4. Make emitted values carry their physical facts

Follow [HIR authority](../architecture/hir-authority.md). HIR owns logical identity, semantics, effects and proofs. Lowering chooses a legal representation for this value and target. The emitter records the actual LLVM result type at definition. A value can be optimized away. No type-wide layout, new keyword or application-specific knowledge follows.

Inventory the existing typed registers, width writers, snapshots, direct text writes and fallback readers. Reuse an existing handle where it can express the actual physical type and function lifetime. Start with one common producer and its entire consumer chain. Test narrow integers, Boolean results, pointer conversions and machine-width changes. Expand to arguments, loads, casts, calls, phi nodes, aggregates and generated helpers. Keep constants and void results distinct from instruction definitions.

Use one authoritative writer at a time. During migration compare producer facts with independently parsed definitions in tests. Require positive coverage for each migrated path and force a wrong-width record to fail. Unmigrated emitters retain a verified fallback. Remove a read-time scan only when all definitions visible to that consumer are covered, including generated paths. Retain independent module verification after the final production scan retires. Do not add a second long-lived name-indexed cache.

## 5. Reduce ownership work only where measured

Instrument [NodeSet](../../src/analysis/reclamation/node_set.rs), [storage propagation](../../src/analysis/reclamation/storage.rs) and [root solving](../../src/hir/reclamation.rs). Separate empty, nonempty unchanged and changing operations. Attribute source page volume, words inspected, clone volume and fresh nodes to each group. Compare worker totals separately from elapsed time. The 86% unchanged operation count does not establish an 86% time saving.

| Observed dominant cost | Experiment | Reject when |
|---|---|---|
| Repeated delivery of existing facts | Propagate fresh bits on monotone edges. Seed newly discovered edges with the full existing source set. | Retracted, filtered or killed facts need recomputation that the candidate cannot represent. |
| Repeated scheduling without changed inputs | Wake only dependent constraints when a relevant input changes. Include newly registered dependencies. | A late edge, cycle or changed predicate can miss a necessary wakeup. |
| Per-root copying of common state | Share immutable graph structure while isolating mutable facts and worklists per root. | Contention, retained memory or root-dependent state outweighs the saving. |

Compare exact final facts, alias and escape results, frame eligibility, placement, release sites and order, diagnostics and observable execution across worker counts. Exercise cycles, diamonds, sparse high IDs, repeated pages, partial updates, late edges, removal, conditional moves, cleanup and task capture. Force a missed wakeup and require the solver comparison to fail. If no candidate wins independently, retain the existing solver.

## 6. Qualification and rollback

1. Pin compiler SHA, executable checksum, input hashes, machine, toolchain, flags, target, worker count and cache state. Use isolated clean builds with `cargo build --release`. Reproduce the [application protocol](2026-12-26-224951-native-stability-parallel-batch.md) and the scaling series. Collect work counters separately from timing runs. Verify freshness before and after the measurements.
2. Compare emitted IR before implementation with a controlled replay experiment on the same captured workload. For this compiler-only change the expected IR difference is zero. Compare release-generated bytes directly, run llvm-as and verify after O3. Check native and wasm32, both HIR emission settings, successful and rejected programs, and [cross-target IR](../../scripts/cross_target_ir.sh). Keep the original application HTML checksum and four Chromium responses as independent controls.
3. Interleave baseline and candidate in balanced order for at least five pairs per workload. Separate cold and warm runs. Record raw elapsed times, median paired difference, dispersion, peak RSS, phase counts, generated size and quick-suite duration. Repeat ambiguous results. Reject unexplained regressions, missing cases, changed refusals or an apparent gain confined to instrumentation. Inspect the linked binary and use the locked [comparison harness](../../benchmarks/compare_baseline.sh) for any runtime regression.
4. Per code commit run the [repository checklist](../../AGENTS.md), including quick, complementary conformance, build, changed-directory Praetor and applicable IR checks. Run the full gate before pushing shared changes. Preserve device and bounded proof obligations where affected. Record skipped and unavailable checks. Keep implementation changes independently reversible. Withdraw the smallest failing change and preserve the reproducer, trace and verifier.
5. Update [the roadmap](../ROADMAP.md), [architecture](../architecture/hir-authority.md), cursor and epoch documentation, ownership invariants and test rationale with the corresponding code. Preserve historical explanations of cross-function contamination. No language semantics change. Publish separate dated evidence for each candidate and link back here.

## Runtime comparison register

This planning commit changes no compiler code. **No fresh runtime figures have been collected for this plan.** Lane 8 must populate the full before column in a dated companion record before optimization work begins, then the after column on each qualifying revision. Use the same clean build and `bash benchmarks/build_and_bench.sh --runtime` for both. Record Briev and C times, ratio, output agreement, geometry and any failure for every selected row. Reconcile this inventory against the [live harness](../../benchmarks/build_and_bench.sh) at both revisions. A missing or skipped row remains unverified.

| Runtime case | Before | After |
|---|---|---|
| `ring_buffer` | Pending | Pending |
| `float_math` | Pending | Pending |
| `float_math_nonzero` | Pending | Pending |
| `sparse_dispatch` | Pending | Pending |
| `print_loop` | Pending | Pending |
| `nbody_newton` | Pending | Pending |
| `nbody_newton_accel` | Pending | Pending |
| `nbody_sqrt` | Pending | Pending |
| `nbody_sqrt_idio` | Pending | Pending |
| `fasta` | Pending | Pending |
| `fannkuch_redux` | Pending | Pending |
| `mandelbrot` | Pending | Pending |
| `kalman_filter_runtime` | Pending | Pending |
| `knucleotide` | Pending | Pending |
| `cancel_math` | Pending | Pending |
| `bit_clear` | Pending | Pending |
| `queue_drain` | Pending | Pending |
| `queue_drain_sym` | Pending | Pending |
| `queue_drain_idio` | Pending | Pending |
| `stack_push_pop` | Pending | Pending |
| `interval_step` | Pending | Pending |
| `telemetry_stream` | Pending | Pending |
| `pid_control` | Pending | Pending |
| `matrix_pipeline` | Pending | Pending |
| `accumulator_flush` | Pending | Pending |
| `sweep_sparse` | Pending | Pending |
| `sweep_mid` | Pending | Pending |
| `sweep_dense` | Pending | Pending |
| `sweep_arr` | Pending | Pending |
| `series_converge` | Pending | Pending |
| `global_lifetime` | Pending | Pending |
| `deep_recursion` | Pending | Pending |
| `arena_churn` | Pending | Pending |
| `linked_list` | Pending | Pending |
| `hash_ops` | Pending | Pending |
| `hash_ops_idio` | Pending | Pending |
| `enemy_swarm` | Pending | Pending |
| `recommender` | Pending | Pending |
| `ws_frame` | Pending | Pending |
| `fsm_dispatch` | Pending | Pending |
| `arena_bump` | Pending | Pending |
| `spsc_ring` | Pending | Pending |
| `bridge_glue` | Pending | Pending |
| `bridge_multi` | Pending | Pending |

## Change history

- 2026-12-27T16:02:23+01:00 — Plan created before implementation. This extends the measurement record. No decision superseded.
