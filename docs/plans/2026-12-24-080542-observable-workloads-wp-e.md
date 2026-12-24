---
schema: "codex-work-plan/v1"
created_at: "2026-12-24T08:05:42+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "9ef08370b15683e385cc8793b5c3a86d7242e46a"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-24-075823-benchmark-validity-completion.md", "docs/plans/2026-12-23-221831-benchmark-workload-validity.md", "docs/architecture/benchmark-strategy.md"]
---

# observable-workloads-wp-e

## Purpose

Repair the W2 observable-workload rows from the 2026-12-24 benchmark-validity completion plan (global_lifetime, nbody_newton_accel, ws_frame) and document the three correctness-only rows without weakening either reference.

## Approach and alternatives

Make whole-work observability symmetric: global_lifetime checksums all 64 buffer lanes after the loop and records that the scheduler emits rt_free after the last consumer (arena backing makes rt_free a no-op at runtime; the scheduler's proof is pinned in emitted IR); nbody_newton_accel clamps BODYCOUNT to [0, MAXB] identically on both sides and prints a deterministic aggregate over every body, with the header stating that the default benchmark build probes and runs the generated kernels but may select the CPU lane and must not be reported as device throughput; ws_frame replaces XOR accumulation with a non-cancelling integer checksum over every validation pass on both sides. Keep correctness-only rows compiled/checked but flag them for harness classification.

- Deleting the free, dropping bodies, or making the C reference slower was rejected because it hides missing work. Using volatile/strategy keywords was rejected because observation must follow ordinary semantics. Changing global_lifetime to a manual Free# was rejected because it would stop exercising the scheduler.

## Scope and documentation

Only benchmark workload sources and matched C references for global_lifetime, nbody_newton_accel, ws_frame, and header/classification notes for deep_recursion, series_converge, and bit_clear. No harness, compiler, spec, or result-table edits; W3/W4 own those shared files.

## Verification

- Build the changed Briev workloads and C references with the harness flags; compare outputs at BOUND/BODYCOUNT 5, 7, and a non-multiple geometry plus the timed geometry; inspect linked IR/asm for the global_lifetime post-loop rt_free, nbody body-wide checksum, and ws_frame non-cancelling sum; run focused harness correctness checks and git diff --check. Record full runtime rebaseline as W4, not here.

## Reference baseline

The pre-repair 2026-12-23 runtime table is historical context only; W4 replaces
it with the integrated re-baseline after W1–W3 land.

| Row | Pre-repair Briev | Pre-repair C | Ratio | Audit finding |
| --- | ---: | ---: | ---: | --- |
| `nbody_newton_accel` | 1.355045s | 0.129064s | 10.4990x C | body 0 only; unbounded `BODYCOUNT` |
| `global_lifetime` | 0.030803s | 0.070614s | 0.4362x Briev | buffer writes not all observed; free-count claim stale |
| `ws_frame` | 0.015692s | 0.014189s | 1.1059x C | XOR cancelled across four identical passes |
| `deep_recursion` | 0.000000s | 0.000389s | unresolved | tiny work dominated by process overhead |
| `series_converge` | 0.000000s | 0.000319s | unresolved | watchdog fires before meaningful timed work |
| `bit_clear` | 0.000693s | 0.000166s | 4.1824x C | 63-iteration work at timer noise floor |

## Results and evidence (2026-12-24)

- **`global_lifetime`.** The scheduler was not missing: emitted IR contains
  `call i64 @rt_free(ptr %t105)` in the post-loop `.cm_end_37` block, after the
  last `life` iteration; there is no manual free. Under the standard arena
  backing `rt_free` is a runtime no-op because region leave reclaims the
  allocation, while the C reference keeps its explicit `free()`. The source now
  reads each stored slot back into a non-negative checksum, so every buffer
  store is consumed on both sides. Outputs matched at BOUND=0, 1, 5, 7, 63, 64,
  65, and 5,000,000 (for example BOUND=5 `10`, BOUND=7 `21`, BOUND=5M
  `4999936,12499997500000`).
- **`nbody_newton_accel`.** `BODYCOUNT` now clamps to `[0, MAXB]` and `BOUND` to
  non-negative values on both sides; zero-body and zero-bound paths terminate
  instead of hanging. The report checksums the squared norm of every body's
  final position and velocity, and the C reference matches the same left-to-right
  grouping. Outputs matched at BODYCOUNT/BOUND 16/5, 17/7, 0/3, 0/0, 5000/1,
  4096/2, 4096/0, and -3/-2. Default compilation still emits both SPIR-V kernels
  (`init_bodies`, `step_bodies`); `BRIEV_ACCEL_VERBOSE=1` on this host reports
  `verdict=0`, i.e. the default try-mode probe selects the CPU lane. The recorded
  ratio is therefore CPU work, not device throughput.
- **`ws_frame`.** Replaced the pass-cancelling XOR with a positional rolling
  checksum over every payload byte and every validation pass on both sides,
  preserving the corpus, pass count, and validation count. Output now matches
  `1783761120016384` (`invalid=0`, `ticks=16384`).
- **Correctness-only rows.** Added explicit non-timed classification comments to
  `deep_recursion.bv`, `series_converge.bv`, and `bit_clear.bv` while leaving
  their checks intact. The W3 harness reports `CLASS=correctness-only` and
  `MATCH` for all three.
- **Scope/contracts.** No compiler, harness, specification, or historical result
  file was edited. W3 owns the harness/runbook/architecture-doc declarations and
  W4 owns the authoritative re-baseline; this plan only changes the six workload
  sources/C references and three workload classification headers.
- **Evidence.** Builds, linked IR, C references, and per-geometry outputs are in
  `/home/randozart/.cache/briev-wp-e-observable-20261224/` (`results.txt`,
  `global/ir-free.txt`, `nbody/lane.txt`). Focused
  `benchmarks/build_and_bench.sh --correctness` runs reported `MATCH` for
  `global_lifetime`, `ws_frame`, `nbody_newton_accel`, `deep_recursion`,
  `series_converge`, and `bit_clear`. The scheduler unit test
  `backend::llvm::tests::test_loop_txn_last_consumer_emits_free_after_loop`
  passed.

## Change history

- 2026-12-24T08:05:42+01:00 — Plan created before implementation.

- 2026-12-24T08:18:22+01:00 — Focused workload verification and scheduler IR proof recorded; awaiting final integration gates.

- 2026-12-24T08:26:11+01:00 — Final validation: scripts/gate.sh quick passed (manifest target/gate-results/20261224T071941Z-45c12e6e3050/manifest.json), complementary briev-compiler conformance selection passed, cargo fmt --check and git diff --check clean. Focused correctness for all six rows MATCH; W4 still owns the authoritative timed re-baseline.
