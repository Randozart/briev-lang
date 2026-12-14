---
schema: "codex-work-plan/v1"
created_at: "2026-12-14T20:57:37+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "9d30c8d5d5ae91671da5409ea5d58b211f2c944f"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-14-204254-native-performance-recovery.md"]
---

# native-queue-and-measurement

## Purpose

Restore destructive extraction and prevent invalid benchmark wins.

## Approach and alternatives

Use Kintsugi drafts for scaffold mutation, AST/HIR proof and checked timing. Baseline 9d30c8d5d. Scratch IR evidence and full paired matrix in related plan. Reject if Count or value disagrees, either emitter crashes or late failures get a ratio.

- Keeping all growth checks masks corruption but leaves extraction incorrect. Do not waive mismatches.

## Scope and documentation

Collection scaffold and length proof, benchmark harness, regression tests, BUGS and architecture rationale. Preserve custom operator and fixed storage behavior, timed output and GPU telemetry.

## Verification

- Disprove on old compiler, Valgrind boundaries and 50M parity, harness negative controls, release runtime before and after, build, quick, conformance, full and Praetor.

## Results and evidence

### Baseline at 9d30c8d5d

Release build and full runtime suite. All old numbers are provisional, including the invalid queue win. The old timer discarded failures and checked only BOUND 5. The [investigation](2026-12-14-204254-native-performance-recovery.md) records the independent paired measurements and linked IR experiment.

| Benchmark | Briev | C | Ratio | Winner | Correct |
|---|---|---|---|---|---|
| ring_buffer | 0.0541s | 0.0531s | 1.02x | C | MATCH |
| float_math | 0.0554s | 0.0583s | 0.95x | Briev | MATCH |
| float_math_nonzero | 0.1648s | 0.1432s | 1.15x | C | MATCH |
| sparse_dispatch | 0.0531s | 0.0633s | 0.84x | Briev | MATCH |
| print_loop | 0.0293s | 0.0544s | 0.54x | Briev | MATCH |
| nbody_newton | 3.7659s | 5.7181s | 0.66x | Briev | MATCH |
| nbody_newton_accel | 1.4804s | 0.0916s | 16.16x | C | MATCH |
| nbody_sqrt | 1.9801s | 2.4152s | 0.82x | Briev | MATCH |
| nbody_sqrt_idio | 2.1327s | 2.9580s | 0.72x | Briev | MATCH |
| fasta | 0.1928s | 0.2781s | 0.69x | Briev | MATCH |
| fannkuch_redux | 0.0528s | 0.0537s | 0.98x | Briev | MATCH |
| mandelbrot | 0.6641s | 0.5897s | 1.13x | C | MATCH |
| kalman_filter_runtime | 0.4214s | 0.1577s | 2.67x | C | MATCH |
| knucleotide | 0.1825s | 0.1793s | 1.02x | C | MATCH |
| cancel_math | 0.0469s | 0.0626s | 0.75x | Briev | MATCH |
| bit_clear | 0.0001s | 0.0003s | 0.33x | Briev | MATCH |
| queue_drain | 0.0279s | 0.0543s | 0.51x | Briev | MATCH |
| queue_drain_sym | 0.0284s | 0.0484s | 0.59x | Briev | MATCH |
| queue_drain_idio | 0.0007s | 0.0503s | 0.01x | Briev | MATCH |
| stack_push_pop | 0.0221s | 0.0470s | 0.47x | Briev | MATCH |
| interval_step | 0.0541s | 0.0587s | 0.92x | Briev | MATCH |
| telemetry_stream | 0.1358s | 0.1458s | 0.93x | Briev | MATCH |
| pid_control | 0.3169s | 0.3057s | 1.04x | C | MATCH |
| matrix_pipeline | 0.2501s | 0.4721s | 0.53x | Briev | MATCH |
| accumulator_flush | 0.0849s | 0.1170s | 0.73x | Briev | MATCH |
| sweep_sparse | 0.1557s | 0.1314s | 1.18x | C | MATCH |
| sweep_mid | 0.1414s | 0.2815s | 0.50x | Briev | MATCH |
| sweep_dense | 0.3054s | 0.3541s | 0.86x | Briev | MATCH |
| sweep_arr | 0.3058s | 0.3758s | 0.81x | Briev | MATCH |
| series_converge | 0.0002s | 0.0004s | 0.50x | Briev | MATCH |
| global_lifetime | 0.0314s | 0.0604s | 0.52x | Briev | MATCH |
| deep_recursion | 0.0002s | 0.0003s | 0.67x | Briev | MATCH |
| arena_churn | 0.0308s | 0.0849s | 0.36x | Briev | MATCH |
| linked_list | 0.8989s | 1.7899s | 0.50x | Briev | MATCH |
| hash_ops | 0.8630s | 0.8320s | 1.04x | C | MATCH |
| hash_ops_idio | 2.0486s | 0.7522s | 2.72x | C | MATCH |
| enemy_swarm | 0.0938s | 0.1096s | 0.86x | Briev | MATCH |
| recommender | 0.0149s | 0.0118s | 1.26x | C | MATCH |
| ws_frame | 0.0195s | 0.0131s | 1.49x | C | MATCH |
| fsm_dispatch | 0.1483s | 0.1662s | 0.89x | Briev | MATCH |
| arena_bump | 0.5556s | 0.0474s | 11.72x | C | MATCH |
| spsc_ring | 0.1825s | 0.0692s | 2.64x | C | MATCH |
| bridge_glue | done |  |  |  | MATCH |
| bridge_multi | done |  |  |  | PASS |


## Change history

- 2026-12-14T20:57:37+01:00 — Plan created before implementation.


## Resume handoff — 2026-12-14T21:40+01:00

### State

- Worktree: `/tmp/briev-agents.Kg3DJb/publish-final`, detached `9d30c8d5d` on top of pushed `8f98ff14b`; primary checkout was deliberately left untouched.
- **No implementation commit exists yet.** Preserve the uncommitted worktree. Do not run `git restore`, `git checkout --`, or reset.
- Uncommitted implementation: `src/backend/llvm/coll_scaffold.rs` (checked decrementing `synth_pop`), `src/analysis/coll_length.rs` and `src/hir/coll_length.rs` (only direct `~<-` credits a pop; custom collection operators fail closed; unproved sibling of a shared base type vetoes guard removal), matching unit/parity tests in `src/backend/llvm/tests.rs` and `tests/hir_coll_length_parity.rs`.
- Uncommitted harness: `benchmarks/build_and_bench.sh`, new `benchmarks/compare_output.py`, new `scripts/tests/test_native_benchmark.py` (actual harness negative controls), plus `BUGS.md` and `docs/architecture/collection-index-writes.md`. `benchmarks/RUNS.md` is generated/dirty and must not be staged. `target` is a symlink and untracked.
- Private evidence lives in `../race/work/`; initial survey and linked experiments are in `docs/plans/2026-12-14-204254-native-performance-recovery.md`.
- Local worker is Kintsugi behind the VITRIOL alias `Lapis Occultus`; use `python3 ~/.codex/skills/vitriol-delegate/ask.py local < prompt`. No GPT subagents were used.

### Verified so far

- New parity tests: 4 passed, including native execution through both HIR emitters and empty extraction trapping.
- Before fix, the same 2 new compiler tests failed on the old build (`../race/work/disprove`): one caught the unsound proof, one reproduced heap corruption.
- Release queue binary: 89-byte output matches the C cross-reference at BOUND 50,000,000; now 0.180 s vs 0.050 s C (3.63x, C wins). Valgrind at 15, 16, 17 and 100,000 iterations reports 0 invalid accesses. It still reports 24 direct + 128 indirect bytes lost at exit.
- Harness negative controls: `python3 -m unittest discover -s scripts/tests` has 40 passing tests. The old queue binary now fails at the timed bound with no ratio. `../race/work/after` is the 44-row fresh run: queue now passes, but 9 rows fail full-bound numerical validation (revealing issues the old BOUND=5 harness hid): `float_math`, `nbody_newton`, `nbody_sqrt`, `nbody_sqrt_idio`, `kalman_filter_runtime`, `accumulator_flush`, `sweep_mid`, `sweep_dense`, `sweep_arr`.
- Praetor findings are identical to baseline for all six checked directories; no new findings were introduced by this diff.

### Open failures to resolve before committing

1. **Briev unit test semantics mismatch.** `cargo test --workspace` (full gate exit 100) leaves 2 failures. `backend::llvm::tests::test_arrow_consume_selects_copyfrom_vs_extractfrom` fails because plain `<- q` still falls back to scaffolded `ExtractFrom` (`get(i)` is parameterized) and pops at runtime, while the new proof treats plain `<-` as non-decrementing. Decide the intended arrow contract (spec §4742; fallback in `emit_toplevel.rs` and `coll_scaffold.rs`) and make proof, emission, and this test agree without weakening soundness. If plain `<-` genuinely falls back to pop, it needs an explicit proven fallback rather than blanket credit.
2. **Harness cap guard test.** Full gate also fails `briev-compiler::benchmark_compile::the_harness_caps_every_timed_run`: it searches for exact textual `timeout "$cap" "$TIMER_BIN"` / `timeout "${BENCH_TIME_CAP:-120}" "$TIMER_BIN"` and finds 0, even though the rewritten `time_sample()` calls `timeout -k 2 "$cap" "$TIMER_BIN"`. Update `tests/benchmark_compile.rs` to assert every actual timer invocation is capped (parse/structural check with positive floor), and add a disproof that removing the cap makes it fail. Do not restore the old faulty harness shape merely to satisfy the string match.
3. **Full-bound numerical validation.** The new harness correctly withholds ratios for the 9 rows above. Do not loosen tolerance or restore BOUND=5-only checking. Investigate grouping first: strict C (`-ffp-contract=off`) made `float_math` and `kalman` match on a quick probe, and `accumulator_flush` matched under `%.9g`; CPU N-body cases already differ at step one. Record exact evidence and fix arithmetic or comparator only with justified behavior. The harness's current comparator accepts all-decimal lines with strict 1e-5 tolerance and rejects non-decimal mixed lines.
4. **Queue exit leak.** Valgrind reports 152 bytes lost at return. Kintsugi's first lifetime explanation was wrong (`__briev_region_restore` only restores the current pointer; it does not free). Trace allocation/adoption/export and main-invariant handling before adding cleanup. Do not add frees by trial.
5. **Restore green gates, then commit.** `../race/work/quick.rc=1`, `full.rc=100`, `after.rc=1`; `conf.rc=0` (selected test passed). After fixing the two test failures run:
   - `cargo build`
   - `bash scripts/gate.sh quick`
   - `cargo nextest run -p briev-compiler --lib -E 'test(~conformance_sweep)' --no-tests fail`
   - `bash scripts/gate.sh full`
   - fresh `cargo build --release` and `bash benchmarks/build_and_bench.sh --runtime` (expect real numeric rows to fail until fixed; report honestly)
   - `praetor validate --warn --target` over changed directories (baseline already has many findings; only ensure no new ones)
   - Kani for safety-critical logic (there is no existing coll-length Kani harness; add one only if appropriate).
   Commit the implementation and tests only after required checks are green; include disproof evidence in the commit message per Rule 27. Update plan results and preserve the historical survey.

### Next optimization work after this correctness unit lands

- Queue remains 3.63x slower than C after fixing memory corruption; investigate region bookkeeping/reclamation before claiming any win.
- Then follow the ranked experiments in the related performance plan: SPSC region-effect summaries (scratch experiment showed 0.225 -> 0.184 s preserving 162-byte output), arena ownership, hash occupancy/probes, numeric-comparison configuration, and accelerator launch timing.
- Do not change primary checkout or push until current harness and compiler gates are genuinely green and requested.
