---
schema: "codex-work-plan/v1"
created_at: "2026-12-27T21:51:24+01:00"
timezone: "Europe/Amsterdam"
status: "in_progress"
baseline_commit: "10d98d4cb7c7d0bfe7e378f2ba3ef1e96157995c"
supersedes: []
superseded_by: []
related: []
---

# reusable-evidence-and-worktree-lifecycle

## Purpose

Consolidate verified worktrees, qualify AssemBLOCK on pinned Briev and measure reusable ownership evidence.

## Approach and alternatives

Retain the locked baseline and unverified or active trees. Compare direct unions, deltas and scoped memoization against independent recomputation. Preserve release decisions, staged work and diagnostics. Prefer a pinned revision over a mutable developer checkout.

- Reject any change that alters generated IR, skips a required test or changes release evidence. Avoid shared mutable Cargo build directories.

## Scope and documentation

Update the Briev contributor policy and roadmap, plus the AssemBLOCK compiler pin and build instructions. No syntax changes. Preserve existing rationale and staged files.

## Verification

- Check all worktrees, ancestry, ignored content and references, AssemBLOCK make test and smoke on snapshot, release A/B with full runtime tables, cold versus warm invalidation, applicable gates and links.

## Results and evidence

Local evidence key briev-evidence.wWdlqpf9. Append dated observations below.

## Change history

- 2026-12-27T21:51:24+01:00 — Plan created before implementation.

## 27 December · Integration and controlled experiments

The initial 57 registrations included 21 in Projects. Fifteen idle merged
trees passed the ancestry, status, ignored-content and open-handle checks.
Three more carried separate history. The CSS patch matched the five files in
`9a56fb3d7` line for line after excluding its additional gate row. Replaying it
would duplicate tests. The [division migration report](../reports/2026-12-24-compiler-promotion-division-migration.md)
and the graphics gate row are now in main. The 27 concurrent local rows
remain separate. All four run register checks passed. Preserve the baseline
and keep the final gate checkout until the downstream pin qualifies.

Use the [previous field trial](2026-12-27-205541-field-read-propagation.md)
as the control protocol. A direct field transfer must read a snapshot on
self-alias. The incremental arm restricts reads to the intersection of
recently written roots and a stable base only when that list is shorter.
A changed base forces full inspection. Compare complete release, tuple,
region and explicit-free plans and emitted LLVM on the frozen application.
Compare summary dependencies against synchronous rounds including missing
callees, recursion, budget exhaustion and lambda exclusions. Keep any
cross-process evidence advisory until independently replayed. A changed
decision, unbounded memory growth or slower repeated builds rejects adoption.

### Runtime control at 10d98d4cb

Clean locked release archive, one repetition, concurrent qualification.
These times establish coverage. They cannot establish a speedup.

```text
║ Benchmark                 ║ Briev      ║ C          ║ Ratio    ║ Winner ║ Correct   ║
║ ring_buffer               ║ 0.079328s  ║ 0.080187s  ║ 0.9892x  ║ Briev  ║ MATCH     ║
║ float_math                ║ 0.058690s  ║ 0.098026s  ║ 0.5987x  ║ Briev  ║ MATCH     ║
║ float_math_nonzero        ║ 0.189962s  ║ 0.213948s  ║ 0.8878x  ║ Briev  ║ MATCH     ║
║ sparse_dispatch           ║ 0.063165s  ║ 0.049684s  ║ 1.2713x  ║ C      ║ MATCH     ║
║ print_loop                ║ 0.033043s  ║ 0.062331s  ║ 0.5301x  ║ Briev  ║ MATCH     ║
║ nbody_newton              ║ 4.850502s  ║ 7.385766s  ║ 0.6567x  ║ Briev  ║ MATCH     ║
║ nbody_newton_accel        ║ 0.901714s  ║ 0.122388s  ║ 7.3676x  ║ C      ║ MATCH     ║
║ nbody_sqrt                ║ 2.408875s  ║ 3.352210s  ║ 0.7185x  ║ Briev  ║ MATCH     ║
║ nbody_sqrt_idio           ║ 1.870077s  ║ 2.026375s  ║ 0.9228x  ║ Briev  ║ MATCH     ║
║ fasta                     ║ 0.251732s  ║ 0.336469s  ║ 0.7481x  ║ Briev  ║ MATCH     ║
║ fannkuch_redux            ║ 0.067847s  ║ 0.054345s  ║ 1.2484x  ║ C      ║ MATCH     ║
║ mandelbrot                ║ 0.731574s  ║ 0.693089s  ║ 1.0555x  ║ C      ║ MATCH     ║
║ kalman_filter_runtime     ║ 0.459162s  ║ 0.487590s  ║ 0.9416x  ║ Briev  ║ MATCH     ║
║ knucleotide               ║ 0.212244s  ║ 0.206877s  ║ 1.0259x  ║ C      ║ MATCH     ║
║ cancel_math               ║ 0.051857s  ║ 0.066762s  ║ 0.7767x  ║ Briev  ║ MATCH     ║
║ bit_clear                 ║            ║            ║          ║ correctness-only ║ MATCH     ║
║ queue_drain               ║ 0.087195s  ║ 0.083572s  ║ 1.0433x  ║ C      ║ MATCH     ║
║ queue_drain_sym           ║ 0.028664s  ║ 0.057395s  ║ 0.4994x  ║ Briev  ║ MATCH     ║
║ queue_drain_idio          ║ 0.238551s  ║ -          ║ N/A      ║ native ║ PASS      ║
║ stack_push_pop            ║ 0.065041s  ║ 0.056843s  ║ 1.1442x  ║ C      ║ MATCH     ║
║ interval_step             ║ 0.055962s  ║ 0.056282s  ║ 0.9943x  ║ Briev  ║ MATCH     ║
║ telemetry_stream          ║ 0.168666s  ║ 0.172378s  ║ 0.9784x  ║ Briev  ║ MATCH     ║
║ pid_control               ║ 0.357861s  ║ 0.346633s  ║ 1.0323x  ║ C      ║ MATCH     ║
║ matrix_pipeline           ║ 0.295844s  ║ 0.274442s  ║ 1.0779x  ║ C      ║ MATCH     ║
║ accumulator_flush         ║ 0.088010s  ║ 0.137532s  ║ 0.6399x  ║ Briev  ║ MATCH     ║
║ sweep_sparse              ║ 0.184411s  ║ 0.170519s  ║ 1.0814x  ║ C      ║ MATCH     ║
║ sweep_mid                 ║ 0.166307s  ║ 0.172349s  ║ 0.9649x  ║ Briev  ║ MATCH     ║
║ sweep_dense               ║ 0.364186s  ║ 0.397492s  ║ 0.9162x  ║ Briev  ║ MATCH     ║
║ sweep_arr                 ║ 0.397943s  ║ 0.384117s  ║ 1.0359x  ║ C      ║ MATCH     ║
║ series_converge           ║            ║            ║          ║ correctness-only ║ MATCH     ║
║ global_lifetime           ║ 0.069618s  ║ 0.078234s  ║ 0.8898x  ║ Briev  ║ MATCH     ║
║ deep_recursion            ║            ║            ║          ║ correctness-only ║ MATCH     ║
║ arena_churn               ║ 0.040144s  ║ 0.066594s  ║ 0.6028x  ║ Briev  ║ MATCH     ║
║ linked_list               ║ 1.895458s  ║ 1.830449s  ║ 1.0355x  ║ C      ║ MATCH     ║
║ hash_ops                  ║ 0.988035s  ║ 0.916766s  ║ 1.0777x  ║ C      ║ MATCH     ║
║ hash_ops_idio             ║ 0.799380s  ║ 0.757743s  ║ 1.0549x  ║ C      ║ MATCH     ║
║ enemy_swarm               ║ 0.116575s  ║ 0.138132s  ║ 0.8439x  ║ Briev  ║ MATCH     ║
║ recommender               ║ 0.014961s  ║ 0.016060s  ║ 0.9315x  ║ Briev  ║ MATCH     ║
║ ws_frame                  ║ 0.062129s  ║ 0.073562s  ║ 0.8445x  ║ Briev  ║ MATCH     ║
║ fsm_dispatch              ║ 0.153653s  ║ 0.187355s  ║ 0.8201x  ║ Briev  ║ MATCH     ║
║ arena_bump                ║ 0.364344s  ║ 0.175299s  ║ 2.0784x  ║ C      ║ MATCH     ║
║ spsc_ring                 ║ 0.227551s  ║ 0.097595s  ║ 2.3315x  ║ C      ║ MATCH     ║
║ bridge_glue               ║            ║            ║          ║ bridge ║ PASS      ║
║ bridge_multi              ║            ║            ║          ║ bridge ║ PASS      ║
```

### 27 December · Results and adoption boundary

Six tool-free DeepSeek Flash reviews supplied transfer, worklist, summary
and cache proposals. All measurements used local builds. The changed-root
arm used an epoch-indexed write list with a full-read fallback to avoid a
pending set per reader. Both this and direct field merging were scratch
experiments. Neither ships. Direct merging reduced union input pages from
13,707,950,984 to 13,651,004,985 (0.42%). The incremental arm did not
further reduce that count and required an additional write log. One run
each took 134.217 and 133.538 seconds with peak RSS of 1,172,932 and
1,194,128 KiB. That evidence does not justify either change.

The [lifetime pass](../../src/hir/allocation_lifetime.rs) can reuse
facts within a solve because its only changing inputs are the callee
summaries. The implementation records actual lookups including failures,
keeps synchronous publication and projects site evidence from the
converged wave. See [authority](../architecture/hir-authority.md#allocation-lifetime-certificates).
This also avoids the final redundant body traversal. Dropping dependency
recording made three tests fail. The transitive case incorrectly allowed
sites 23 and 30 where only 30 was proven. All 14 focused tests passed
after restoring the lookup. The comparison exercises a full-sweep oracle
and explicit positive and negative site expectations.

| Frozen application run | Lifetime seconds | Elapsed seconds | Peak KiB |
|---|---:|---:|---:|
| Control 1 | 19.699 | 136.736 | 1151256 |
| Summary 1 | 15.298 | 129.920 | 1122632 |
| Summary 2 | 14.843 | 129.913 | 1123344 |
| Control 2 | 21.111 | 145.939 | 1130596 |
| Control 3 | 24.451 | 167.882 | 1308100 |
| Summary 3 | 14.584 | 126.211 | 1258996 |

Each invocation checked 89 input hashes and used a 24 GiB address-space
limit. All eight arms matched the control byte for byte on LLVM, release,
tuple placement, region frame and explicit-free plans. The application's
explicit-free set was empty, so the positive unit controls matter.
Median lifetime fell about 30%. Parallel builds and gates varied during
these measurements. Treat elapsed times as provisional. Timings cover
the instrumented experiment before helper extraction and diagnostic
refactoring. No hardware throughput claim follows from these runs.

The owner registry in the earlier reclamation pass remains a separate
opportunity. Each owner currently clones the declaration map and the
ordered reducer extends it. Specialized calls register additional IDs.
Before sharing a base map, verify same-name replacement and ordering,
empty graphs and initializer handling. A cached body cannot stand in for
root-dependent incoming storage and escape facts.

The generic manifest tests exposed stale importer hits and persisted
proof flags. Both controls failed before the fix and passed afterwards.
[Persistent proof boundary](../architecture/incremental-compilation.md#persistent-proof-boundary--27-december-2026)
records the remaining independent checker and invalidation requirements.
No persistent semantic hits are enabled.

### Runtime after summary reuse

Locked release with the final compiler changes, same harness and one
repetition. All 44 cases passed. All 42 non-bridge LLVM files matched
the control exactly. Of those linked binaries, 41 matched. The accelerator
binary differs and embeds different absolute Rust runtime paths. Its
text sections also differ. No device performance conclusion is warranted.

```text
║ Benchmark                 ║ Briev      ║ C          ║ Ratio    ║ Winner ║ Correct   ║
║ ring_buffer               ║ 0.093203s  ║ 0.069062s  ║ 1.3495x  ║ C      ║ MATCH     ║
║ float_math                ║ 0.048907s  ║ 0.086310s  ║ 0.5666x  ║ Briev  ║ MATCH     ║
║ float_math_nonzero        ║ 0.168858s  ║ 0.187594s  ║ 0.9001x  ║ Briev  ║ MATCH     ║
║ sparse_dispatch           ║ 0.055327s  ║ 0.046536s  ║ 1.1889x  ║ C      ║ MATCH     ║
║ print_loop                ║ 0.030821s  ║ 0.054487s  ║ 0.5656x  ║ Briev  ║ MATCH     ║
║ nbody_newton              ║ 4.984648s  ║ 7.304013s  ║ 0.6824x  ║ Briev  ║ MATCH     ║
║ nbody_newton_accel        ║ 0.877655s  ║ 0.095839s  ║ 9.1575x  ║ C      ║ MATCH     ║
║ nbody_sqrt                ║ 2.457914s  ║ 3.295761s  ║ 0.7457x  ║ Briev  ║ MATCH     ║
║ nbody_sqrt_idio           ║ 1.856935s  ║ 2.043864s  ║ 0.9085x  ║ Briev  ║ MATCH     ║
║ fasta                     ║ 0.226598s  ║ 0.289811s  ║ 0.7818x  ║ Briev  ║ MATCH     ║
║ fannkuch_redux            ║ 0.057301s  ║ 0.087289s  ║ 0.6564x  ║ Briev  ║ MATCH     ║
║ mandelbrot                ║ 0.773803s  ║ 0.686728s  ║ 1.1267x  ║ C      ║ MATCH     ║
║ kalman_filter_runtime     ║ 0.481810s  ║ 0.482149s  ║ 0.9992x  ║ Briev  ║ MATCH     ║
║ knucleotide               ║ 0.216331s  ║ 0.198914s  ║ 1.0875x  ║ C      ║ MATCH     ║
║ cancel_math               ║ 0.053287s  ║ 0.056571s  ║ 0.9419x  ║ Briev  ║ MATCH     ║
║ bit_clear                 ║            ║            ║          ║ correctness-only ║ MATCH     ║
║ queue_drain               ║ 0.098061s  ║ 0.071904s  ║ 1.3637x  ║ C      ║ MATCH     ║
║ queue_drain_sym           ║ 0.030466s  ║ 0.056823s  ║ 0.5361x  ║ Briev  ║ MATCH     ║
║ queue_drain_idio          ║ 0.194761s  ║ -          ║ N/A      ║ native ║ PASS      ║
║ stack_push_pop            ║ 0.063594s  ║ 0.072289s  ║ 0.8797x  ║ Briev  ║ MATCH     ║
║ interval_step             ║ 0.055663s  ║ 0.055630s  ║ 1.0005x  ║ C      ║ MATCH     ║
║ telemetry_stream          ║ 0.146243s  ║ 0.160152s  ║ 0.9131x  ║ Briev  ║ MATCH     ║
║ pid_control               ║ 0.357638s  ║ 0.396218s  ║ 0.9026x  ║ Briev  ║ MATCH     ║
║ matrix_pipeline           ║ 0.308021s  ║ 0.274709s  ║ 1.1212x  ║ C      ║ MATCH     ║
║ accumulator_flush         ║ 0.088046s  ║ 0.134949s  ║ 0.6524x  ║ Briev  ║ MATCH     ║
║ sweep_sparse              ║ 0.183678s  ║ 0.165626s  ║ 1.1089x  ║ C      ║ MATCH     ║
║ sweep_mid                 ║ 0.180048s  ║ 0.175390s  ║ 1.0265x  ║ C      ║ MATCH     ║
║ sweep_dense               ║ 0.392026s  ║ 0.379053s  ║ 1.0342x  ║ C      ║ MATCH     ║
║ sweep_arr                 ║ 0.398280s  ║ 0.378988s  ║ 1.0509x  ║ C      ║ MATCH     ║
║ series_converge           ║            ║            ║          ║ correctness-only ║ MATCH     ║
║ global_lifetime           ║ 0.069217s  ║ 0.079123s  ║ 0.8748x  ║ Briev  ║ MATCH     ║
║ deep_recursion            ║            ║            ║          ║ correctness-only ║ MATCH     ║
║ arena_churn               ║ 0.035538s  ║ 0.069804s  ║ 0.5091x  ║ Briev  ║ MATCH     ║
║ linked_list               ║ 1.912244s  ║ 1.819107s  ║ 1.0511x  ║ C      ║ MATCH     ║
║ hash_ops                  ║ 0.800870s  ║ 0.723116s  ║ 1.1075x  ║ C      ║ MATCH     ║
║ hash_ops_idio             ║ 0.730937s  ║ 0.683303s  ║ 1.0697x  ║ C      ║ MATCH     ║
║ enemy_swarm               ║ 0.097944s  ║ 0.124066s  ║ 0.7894x  ║ Briev  ║ MATCH     ║
║ recommender               ║ 0.016611s  ║ 0.014720s  ║ 1.1284x  ║ C      ║ MATCH     ║
║ ws_frame                  ║ 0.061144s  ║ 0.057785s  ║ 1.0581x  ║ C      ║ MATCH     ║
║ fsm_dispatch              ║ 0.183207s  ║ 0.197319s  ║ 0.9284x  ║ Briev  ║ MATCH     ║
║ arena_bump                ║ 0.392270s  ║ 0.174866s  ║ 2.2432x  ║ C      ║ MATCH     ║
║ spsc_ring                 ║ 0.216400s  ║ 0.082310s  ║ 2.6290x  ║ C      ║ MATCH     ║
║ bridge_glue               ║            ║            ║          ║ bridge ║ PASS      ║
║ bridge_multi              ║            ║            ║          ║ bridge ║ PASS      ║
```

### Verification and application follow-up at 22:31 CET

The final quick gate passed 5,056 tests and the complementary conformance
sweep passed. Six allocation lifetime integration tests passed. Cargo build
completed with existing warnings. Praetor reported 2,188 diagnostics across
src on the cache change and 149 across src/hir on the final solver. None
named the respective changed file. No Kani, full push gate or device
qualification was run for this local change.

Twenty-one idle worktrees were retired including three under the private
cache. Thirty-six registrations remain, including 33 outside Projects.
The primary checkout, locked baseline and an active downstream dependency
remain in Projects. AssemBLOCK commit `2bd4444` reproduces the previously
promoted compiler from `843782d0c` byte for byte. The other session's
word-lens checkout still invokes the old path. Retain it until consumers
migrate. The newer candidate has a separate browser regression to isolate.
