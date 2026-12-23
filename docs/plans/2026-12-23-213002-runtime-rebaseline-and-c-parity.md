---
schema: "codex-work-plan/v1"
created_at: "2026-12-23T21:30:02+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "66e988357ad200f770b62183bd395f9b97a414ba"
supersedes: []
superseded_by: []
related:
  - "docs/plans/2026-12-20-153645-stability-feedback-and-c-parity.md"
  - "docs/plans/2026-12-20-154259-compiler-delivery-and-accelerator-boundary.md"
  - "docs/plans/2026-12-22-223031-batch-sixteen.md"
  - "benchmarks/results/2026-12-22-batch-sixteen.md"
---

# Runtime re-baseline and C-parity investigations

## Purpose

Start the next leg with a trustworthy runtime baseline on the current host and
turn the remaining C wins into general compiler work. The host CPU changed
(`Intel Xeon E5-2697A v4`, 32 threads), so absolute timings from the
2026-12-22 table are historical only. Briev/C ratios and paired same-host A/B
runs are the decision evidence.

## Scope

Runtime benchmark harness and result records; DeepSeek/Caduceus read-only
investigations; general compiler/runtime changes selected from those findings;
then a separate verification-speed and ledger pass. No language syntax change
is planned. No benchmark may be weakened, dropped, or special-cased by name.

## Approach

1. **Freeze the starting point.** Use a clean detached worktree at
   `66e988357ad200f770b62183bd395f9b97a414ba`, build with
   `cargo build --locked --release --bin brievc`, and run
   `BENCH_REPS=5 bash benchmarks/build_and_bench.sh --runtime` while no other
   build or timing process is active. Capture the full stdout/stderr and host
   facts outside the repository; record the summary and per-row ratios in
   `benchmarks/results/2026-12-23-runtime-rebaseline.md`. `benchmarks/RUNS.md`
   receives the generated run row.
2. **Investigate the C-led families in parallel, without concurrent timing.**
   Give DeepSeek workers bounded source/history/IR excerpts and one concrete
   question each:
   - allocation and movement: `queue_drain_idio`, `arena_bump`, `hash_ops_idio`,
     `queue_drain`, `hash_ops`;
   - ordered handoff: `spsc_ring`;
   - numeric/device loops: `nbody_newton_accel`, `nbody_sqrt_idio`,
     `matrix_pipeline`, `mandelbrot`;
   - dispatch/iteration: `ring_buffer`, `sparse_dispatch`, `fannkuch_redux`,
     `knucleotide`, `pid_control`, `sweep_sparse`, `recommender`, `ws_frame`;
   - measurement: `bit_clear`, `series_converge`, and every row whose winner
     flips between identical-IR runs.
   Workers do not run timings or modify the tree. The coordinator recovers fast
   eras, reads removal rationale, inspects linked IR/disassembly and rejects
   hypotheses without a discriminating test.
3. **Implement only the strongest general changes.** Start with the allocation
   and queue family, then ordered handoff if the evidence is independent. A
   change must name the general pass/proof consumer it extends, preserve
   contracts and observable effects, and pass a focused correctness control and
   a same-host A/B before promotion. Keep one timing campaign on the host at a
   time.
4. **Separate verification-speed campaign.** After runtime work is published,
   measure warm quick/full execution against the roadmap targets (<120s quick,
   <360s full) and continue the existing smoke/compile-reuse work without
   weakening test identities or moving work into another mandatory gate.
5. **Ledger and policy cleanup.** Close stale `BUGS.md` entries with current
   reproduction evidence, then obtain owner decisions for the `ws_frame`
   checksum policy and `frgn String` parameter semantics. Hardware/vendor rows
   remain explicitly `OPEN-UNVERIFIED`.

## Meaningful alternatives and tradeoffs

- `QUICK=1` or fewer repetitions would finish sooner but would not provide a
  defensible five-sample fresh baseline; use the default five repetitions.
- Using the shared `target` and `benchmarks/` directory could let concurrent
  sessions replace binaries or contaminate timings. Use a clean detached
  worktree outside the shared checkout.
- Absolute time comparisons against the 2026-12-22 table would confound the CPU
  change. Record absolute times for this host but decide from ratios and
  same-host A/B controls.
- Running runtime timings and verification-speed measurements together would
  contaminate both. Serialize them.

## Affected contracts and documentation

- New result record: `benchmarks/results/2026-12-23-runtime-rebaseline.md`.
- `benchmarks/RUNS.md` generated evidence row.
- If a general codegen pass changes: its architecture/proof-consumption docs
  and rationale comments update in the same commit.
- `BUGS.md` only for bugs proved fixed or newly discovered; no silent closure.

## Verification

- Baseline: clean release build, `--runtime` suite, all rows `MATCH`/`PASS`
  with no `BUILD-FAIL`; record exact commit, binary hash, compiler versions,
  host CPU and used bounds.
- Any candidate: focused regression plus candidate/current A/B on the same host
  with identical flags and inputs, correctness at both smoke and timed bounds.
- Product gates for code changes: `cargo fmt --check`,
  `bash scripts/gate.sh quick`, complementary conformance
  `cargo nextest run -p briev-compiler --lib -E 'test(~conformance_sweep)' --no-tests fail`,
  directory `praetor validate --warn`, and `bash scripts/gate.sh full` before
  pushing shared analysis changes.
- Record worker model/contribution separately from verified repository results.
