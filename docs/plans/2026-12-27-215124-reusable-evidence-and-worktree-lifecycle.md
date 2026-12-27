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
