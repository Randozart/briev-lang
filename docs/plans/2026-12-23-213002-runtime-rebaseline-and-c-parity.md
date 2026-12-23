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


---

## Baseline at `66e988357` (2026-12-23, new host)

Fresh clean detached worktree, release build, `BENCH_REPS=5 --runtime`, default
BOUND=50000000. Absolute times are new-host only; ratios are Briev/C.
The complete record is [the runtime re-baseline](../../benchmarks/results/2026-12-23-runtime-rebaseline.md)
and the full log is private at `/home/randozart/.cache/briev-c-parity-2026-12-23/`.

## Results

| Benchmark | Briev | C | Ratio | Winner | Correct |
| --- | ---: | ---: | ---: | --- | --- |
| ring_buffer | 0.059883s | 0.060066s | 0.9970x | Briev | MATCH |
| float_math | 0.059569s | 0.099994s | 0.5957x | Briev | MATCH |
| float_math_nonzero | 0.193890s | 0.194798s | 0.9953x | Briev | MATCH |
| sparse_dispatch | 0.061383s | 0.054763s | 1.1209x | C | MATCH |
| print_loop | 0.033908s | 0.062016s | 0.5468x | Briev | MATCH |
| nbody_newton | 4.819548s | 7.400354s | 0.6513x | Briev | MATCH |
| nbody_newton_accel | 1.355045s | 0.129064s | 10.4990x | C | MATCH |
| nbody_sqrt | 2.464362s | 3.313201s | 0.7438x | Briev | MATCH |
| nbody_sqrt_idio | 2.839966s | 2.056893s | 1.3807x | C | MATCH |
| fasta | 0.231399s | 0.299571s | 0.7724x | Briev | MATCH |
| fannkuch_redux | 0.064815s | 0.061289s | 1.0575x | C | MATCH |
| mandelbrot | 0.706115s | 0.662099s | 1.0665x | C | MATCH |
| kalman_filter_runtime | 0.475611s | 0.482715s | 0.9853x | Briev | MATCH |
| knucleotide | 0.221945s | 0.221107s | 1.0038x | C | MATCH |
| cancel_math | 0.063599s | 0.068142s | 0.9333x | Briev | MATCH |
| bit_clear | 0.000693s | 0.000166s | 4.1824x | C | MATCH |
| queue_drain | 0.100602s | 0.083646s | 1.2027x | C | MATCH |
| queue_drain_sym | 0.034220s | 0.057394s | 0.5962x | Briev | MATCH |
| queue_drain_idio | 0.220865s | 0.055370s | 3.9889x | C | MATCH |
| stack_push_pop | 0.026953s | 0.055609s | 0.4847x | Briev | MATCH |
| interval_step | 0.067568s | 0.068661s | 0.9841x | Briev | MATCH |
| telemetry_stream | 0.164178s | 0.171730s | 0.9560x | Briev | MATCH |
| pid_control | 0.383008s | 0.363177s | 1.0546x | C | MATCH |
| matrix_pipeline | 0.300840s | 0.286872s | 1.0487x | C | MATCH |
| accumulator_flush | 0.096795s | 0.156898s | 0.6169x | Briev | MATCH |
| sweep_sparse | 0.188072s | 0.176212s | 1.0673x | C | MATCH |
| sweep_mid | 0.178571s | 0.180773s | 0.9878x | Briev | MATCH |
| sweep_dense | 0.379115s | 0.392145s | 0.9668x | Briev | MATCH |
| sweep_arr | 0.383268s | 0.386297s | 0.9922x | Briev | MATCH |
| series_converge | 0.000000s | 0.000319s | 0.0000x | Briev | MATCH |
| global_lifetime | 0.030803s | 0.070614s | 0.4362x | Briev | MATCH |
| deep_recursion | 0.000000s | 0.000389s | 0.0000x | Briev | MATCH |
| arena_churn | 0.040009s | 0.069587s | 0.5749x | Briev | MATCH |
| linked_list | 0.943829s | 1.796363s | 0.5254x | Briev | MATCH |
| hash_ops | 0.698229s | 0.680366s | 1.0263x | C | MATCH |
| hash_ops_idio | 1.883110s | 0.724074s | 2.6007x | C | MATCH |
| enemy_swarm | 0.114110s | 0.131302s | 0.8691x | Briev | MATCH |
| recommender | 0.015182s | 0.015883s | 0.9559x | Briev | MATCH |
| ws_frame | 0.015692s | 0.014189s | 1.1059x | C | MATCH |
| fsm_dispatch | 0.170945s | 0.194574s | 0.8786x | Briev | MATCH |
| arena_bump | 0.420444s | 0.060939s | 6.8994x | C | MATCH |
| spsc_ring | 0.202256s | 0.088354s | 2.2892x | C | MATCH |
| bridge_glue | done |  |  |  | MATCH |
| bridge_multi | done |  |  |  | FAIL |

Counts: **23 Briev wins, 17 C wins, 2 unresolved short-run rows** across
the 42 timed rows. Both bridge checks pass (`bridge_glue` MATCH; `bridge_multi`
PASS on the isolated rerun after linking the cached `koffi` package into the
clean worktree; the first pass failed only because that worktree lacked the
untracked `node_modules` dependency).

## C wins to investigate

- **Allocation / movement:** `arena_bump` 6.90x, `queue_drain_idio` 3.99x,
  `hash_ops_idio` 2.60x, `queue_drain` 1.20x, `hash_ops` 1.03x.
- **Ordered handoff:** `spsc_ring` 2.29x.
- **Device / numeric:** `nbody_newton_accel` 10.50x, `nbody_sqrt_idio` 1.38x,
  `mandelbrot` 1.07x, `matrix_pipeline` 1.05x.
- **Dispatch / iteration:** `sparse_dispatch` 1.12x, `ws_frame` 1.11x,
  `sweep_sparse` 1.07x, `fannkuch_redux` 1.06x, `pid_control` 1.05x,
  `knucleotide` 1.004x.
- **Short measurements:** `bit_clear` 4.18x (both very short);
  `series_converge` and `deep_recursion` are unresolved by the timer.

## Investigation state after baseline

- DeepSeek memos (via `vitriol-delegate`/OpenCode Go, model
  `deepseek-v4.1-flash`) ranked the likely causes. These are hypotheses, not
  verified fixes:
  - `hash_ops_idio`: non-escaping 32-byte `(K,V)` tuple allocation per tick,
    runtime `srem` in inlined probes, i64 occupancy column, and a C reference
    using 2N capacity and 1-byte occupancy. Local linked disassembly of the
    benchmark confirms a `malloc(0x20)` in the hot loop before the probe, so
    the tuple-allocation hypothesis is the first general target; the other
    costs remain unmeasured.
  - `arena_bump`: per-iteration region enter/leave, tail-recursion parameter
    allocas, and repeated `Arena` field loads. `__briev_region_enter/leave`
    appear in the lowered tail loop; need dynamic counts and proof obligations
    before removing them.
  - `spsc_ring`: non-inlined push/pop, `Result` sret, separate `is_ok`/`unwrap`,
    and possible region-bookkeeping cost.
- `queue_drain_idio` is 3.99x slower than its cross-reference C counter; the
  C reference performs no queue work, so workload validity is part of the
  investigation before calling this a compiler miss.
- Decided next implementation target: eliminate the non-escaping aggregate
  allocation generally (escape/SROA proof), then re-run the affected rows and
  a controlled A/B. Arena/SPSC region elision remains a larger proof-first
  follow-up. No code changes have been made yet.


## 2026-12-23 post-baseline reconciliation (DeepSeek investigations)

Three read-only DeepSeek investigations (`deepseek-v4.1-flash`) reported:

1. **`hash_ops_idio` / nonescaping aggregate allocation — confirmed target.**
   The hot loop materializes `(i, i*2)` via `emit_tuple_materialize`
   (`src/backend/llvm/emit_expr.rs:4997`), which becomes
   `__briev_region_malloc(32)` in the linked loop. Direct IR A/B at BOUND=20M:
   current 1.1151s, tuple via `alloca` 0.3338s (3.34x), C reference 0.3258s,
   identical output. Reclamation's AST/HIR method resolution currently skips
   generic member methods and `MemberTransaction`; generic method calls are
   reported unsupported and the escape plan is discarded. The general fix is:
   extend method/reclamation modeling in AST/HIR parity, expose per-allocation
   non-escape facts, and consume them as stack/SSA placement for provably
   nonescaping aggregates, with escaping controls remaining heap-backed.
2. **`arena_bump` — invalid C reference, not an allocator gap.**
   `arena_bump_c` has no malloc/free; Clang removed the unobserved arena work,
   leaving a 10-instruction `sum += i` loop. Briev still performs the real
   stores/loads plus per-iteration region enter/leave and field reloads. Fix
   the reference by adding symmetric post-loop observation before timing; then
   investigate path-sensitive region enter/leave and private-state
   scalarization.
3. **`spsc_ring` — valid row; actual remaining costs.** Reclamation walkers do
   not model `AtomicStore#`, so `sring_push`/`sring_pop` are barriers and
   `region_suspend/restore` stay in the loop (3 instructions removed in a
   diagnostic). `sring_push`, `sring_pop`, `is_ok`, and `unwrap` are already
   inlined; atomic ordering adds no x86 fences; the remaining gap is private
   `SpscRing` header/cell scalarization (42 vs 18 C instructions; a local-scalar
   diagnostic reaches 19). The proof-safe order is: model atomic effects, then
   consume private-allocation scalarization while preserving shared/atomic
   cases.

Benchmark-validity audit additionally found invalid/mismatched rows and
harness defects: `queue_drain_idio` uses a counter-only C reference; C
`arena_bump` folds away the advertised work; `linked_list`, `stack_push_pop`,
`global_lifetime`, `deep_recursion`, `series_converge`, and `bit_clear` have
observability/DCE/short-timer issues; `hash_ops_idio` C uses 2N/char vs Briev
N/i64; `compare_output.py` accepts two empty streams; the local `bc` shim
breaks the zero-time `UNRESOLVED` guard; and the timer reports only user CPU.
The raw baseline table stays historical; corrections are appended to the
results record.

### Next work packages (delegated, disjoint files)

- **WP-A (compiler, DeepSeek):** implement the general nonescaping aggregate
  allocation placement proof/consumption for the tuple case, with positive and
  escaping negative controls; do not change benchmark names or language syntax.
  Focused tests and a direct linked-IR correctness control; no runtime suite.
- **WP-B (harness, DeepSeek):** fix unresolved detection without relying on
  `bc` boolean operators, reject empty-output correctness, record geometry and
  flags, and report system/wall timing alongside user CPU without losing the
  existing harness tests. Do not alter benchmark workloads.
- **WP-C (benchmark validity, DeepSeek):** repair the unambiguous invalid
  workloads (`arena_bump` symmetric checksum, `linked_list`/`stack_push_pop`
  observability and symmetric reclamation) and quarantine/classify
  `queue_drain_idio` rather than treating its counter ratio as C parity. No
  C weakening or user strategy keywords. Verify outputs at small bounds first.


## Implementation and final verification (2026-12-24)

Implemented by DeepSeek v4.1 Flash subagents and integrated/verified by root:

- **WP-A (compiler):** `9ca632aa9` — AST/HIR reclamation now models generic
  member methods and member transactions, exposes per-tuple non-escape
  placement, and HIR/LLVM tuple materialization uses a frame `alloca` for
  proven sites (heap/region allocation stays the default). Direct linked-IR
  control: `hash_ops_idio` hot loop uses `alloca i8, i64 32, align 8`, no
  tuple `malloc`; at BOUND=5,000,000 with one harness sample the Briev output
  matched C, `0.084021s` vs `0.085129s` (0.9869x). The C reference still has
  the documented 2N/char vs N/i64 mismatch, so this is not a final C-parity
  claim.
- **WP-B (harness):** `29aa326ec` + `56cb1684a` + `cc122a447` — replaced `bc`
  boolean checks with `benchmarks/bench_stats.py` (zero user time is
  `UNRESOLVED`), rejects empty/blank output at timed bounds while allowing
  only the BOUND=5 smoke check to be empty, records user/system/wall timing,
  effective geometry and exact flags, and runs `queue_drain_idio` native-only
  with no C ratio.
- **WP-C (workloads):** `a9a8fcdd9` — `arena_bump` checksums initialized
  backing slots on both sides; `linked_list` traverses/checksums and reclaims
  symmetrically; `stack_push_pop` observes popped values; `queue_drain_idio`
  is explicitly quarantined from C-parity timing.
- **Integration:** `631c18bad` strips the owned `_start` in the foreach
  destructure plain-clang test and refreshes the nested-dominance skeleton;
  `d446e8cee` lowers the width-literal budget `emit_expr.rs` 417 -> 416.

Post-fix validation (single sample at BOUND=5,000,000 for the changed rows,
provisional, not the formal 50M baseline): `arena_bump` 0.049925s vs C
0.020655s (2.417x C), `linked_list` 0.403609s vs C 0.202887s (1.989x C),
`stack_push_pop` 0.008586s vs C 0.006652s (1.291x C), `queue_drain_idio`
native-only 0.024470s PASS with no ratio. The arena C reference now retains
real stores/checksum work, so the earlier bogus 6.9x ratio is gone.

Final gates: `bash scripts/gate.sh quick` pass (4901/4901,
manifest `20261223T230421Z-3eca933b8829`); complementary conformance
selection 1 passed; Python harness tests 89 passed; `cargo fmt --all --
--check` clean; `bash scripts/gate.sh full` 5641 passed, 24 skipped.

### Remaining work after this leg

- Re-run the full runtime suite on the new host/current tip with the repaired
  workloads and harness (the old 42-row table is now partly superseded).
- Resolve the remaining benchmark-validity audit items: `global_lifetime`
  reclamation observation, `ring_buffer` single-producer coverage,
  `deep_recursion`/`series_converge`/`bit_clear` timing, `nbody_newton_accel`
  geometry/output, `hash_ops_idio` matched-capacity C reference, and
  `bridge_multi` clean-checkout dependency/mismatch exit behavior.
- Continue compilation/test speed and HIR-authority work from the roadmap.
