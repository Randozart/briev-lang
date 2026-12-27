---
schema: "codex-work-plan/v1"
created_at: "2026-12-27T22:54:26+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "65776c5bf71eb372f2907d794f4a87f079b4f2ae"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-27-215124-reusable-evidence-and-worktree-lifecycle.md"]
---

# qualification-and-ownership-wave

## Purpose

Reconcile upstream without losing concurrent edits. Verify pinned browser behavior and isolate the 512-item delay. Measure owner ID duplication and advance checked HIR, syntax and runtime work.

## Approach and alternatives

Compare identical app inputs locally. Inspect compiler changes and active dependencies. Test owner map sharing in a private archive, compare plans and LLVM, invalidate on specialization. Require independent replay for persisted proofs.

- Reject a broad cache, changed semantics, weakened timeouts or unmeasured speedups. Keep the existing implementation when evidence is inconclusive.

## Scope and documentation

Briev main 65776c5bf, AssemBLOCK eabba63 plus d2f4e1b. Update the roadmap and applicable architecture contracts, preserve existing rationale and formatting. No unqualified pin upgrade.

## Verification

- Full gate before shared push, diff and link checks, focused positive and adverse tests, quick plus conformance and Praetor for compiler edits. Verify application merge against upstream tests. Before adoption compare full runtime tables and release plans. Evidence briev-next.sHMxqBWL.

## Results and evidence

### 27 December 2026 · controls and observations

* Briev started at `65776c5bf`. The workspace ran 5,890 tests successfully
  with 26 skipped before publishing the nine waiting commits. The separate
  AssemBLOCK integration at `c802c31` kept the promoted `843782d0c` compiler.
  Nine format tests, a 198-file scan, 38 model tests and a Volume II browser
  replay passed there. The replay used existing, hash-checked assets.
* All browser comparisons below use frozen application `ed4fc43` and a
  generated project containing 512 MOV instructions. Check the saved
  notice and model count. Profiling used Chromium CDP and allowed 60 s to
  diagnose a click. The independent smoke suite retains its 5 s deadline.
  Foreign application inputs stayed local.
* On the original release, two measured clicks took 13,450 and 12,964 ms.
  Replacing only the JavaScript free list took 12,248 and 11,925 ms and
  still failed the smoke deadline. The transfer runtime and a literal
  producer dominated the resulting profile. The older promoted bundle
  measured 2,404 and 2,757 ms as a historical reference only.
* Inspection found 96 LLVM definitions calling the transfer helper without
  entering a frame. Rebuild the actual emitted module after deleting only
  those calls. Use the same `opt` mem2reg and tailcallelim passes, wasm32
  llc, wasm-ld and original exports, then substitute just the Wasm payload.
  The original heap measured 2,075 ms and the revised heap 948 ms. The
  rebuilt compiler with both fixes measured 1,124 ms. These are individual
  diagnostic observations under concurrent load. No speed threshold changed.
* A real frame and an elided relay ran in the same LLVM test. Before the
  fix the relay transferred the producer's result again. The producer
  must retain exactly one transfer. Browser free-list lookup now uses
  binary search and coalesces adjacent spans only. Array insertion may
  still shift elements. Removing the bridge merge failed release order
  0,1,2,4,3 at address 65632 versus 65536. All 120 permutations and
  split/first-fit checks passed with the merge restored.
* The 89-input fixture produced 2,030 root solves. The owner-only arm
  preserved both instrumented plan dumps and the entire LLVM module
  (SHA-256 `b45fa2abc37817a1229b5dffb34e0ee6b292dba6b9029f20bd394421359682b0`).
  Its first solve previously returned both unrelated base declarations
  alongside the specialization. Tests now check two independent generic
  instances and final declaration coverage. On the separate 2,213-root
  frozen app the cumulative clone timer fell from 14.38 to 7.97 s and
  reduction from 23.92 to 17.49 s. These timers sum worker time. They
  are not additive wall-clock savings. Analysis elapsed 121.23 and
  111.39 s in one pair. Repeated isolated runs are needed for attribution.
* `brievc check` accepted a node guarded by global `count < 8` that
  declared a local `count` and incremented it. The negative control
  returned a proven loop recording the global as written. Check resolved
  LHS versions and retain defeat terms from unresolved writes. The local
  counter now defeats the fact. Global progress still passes. All 31 focused
  HIR, descriptor, identity and return tests passed. See the
  [authority boundary](../architecture/hir-authority.md#reclamation-and-loop-proof-boundaries--27-december-2026).

### Runtime and syntax investigations

An allocation probe used a private interposer writing a marker per malloc
and free, capped at 99 each. A destructor-only report missed Briev's direct
exit and was discarded. At bounds 10 and 10,000 the event sequences were
identical for each of `arena_bump` and `spsc_ring`. At 5,000,001 both gained
four allocations and four releases across a print boundary. All six outputs
matched C. The linked arena loop has a malloc on the printing path. These
observations contradict the per-iteration allocation hypothesis.

The ring's two inlined leaf operations suspend and restore region state
even though the emitted bodies have only atomic operations and plain
memory/arithmetic besides those calls. In scratch LLVM remove the two
suspensions and four restorations only. Relink both arms using the
harness's `-O3 -flto -march=native -ffp-contract=off`, section splitting,
garbage collection, runtime C and libm. Rotate control, experiment and C
for nine rounds at 50,000,000 operations. Require byte-identical output
for every execution. Python child resource usage and monotonic time
replaced unavailable GNU time. Mean user/wall seconds were 0.2095/0.2110,
0.1857/0.1872 and 0.0905/0.0917. This provisional experiment is **not**
a shipped optimization. Prove the absence of region observers, allocation,
release, publication, callbacks and unknown effects across all exits first.
Preserve atomic ordering and reject any solution keyed to operation names.
The remaining gap warrants a separate field-load and alias experiment.

The release checker rejected `[[term == x]` and `[x > 0]]` in an ordinary
integer identity definition. It accepted `[true][term == x]`, `[x > 0]`
and the nested list predicate `[[1,2][0] > 0]`. Consuming every double
opening bracket as post-only would break legal code. The proposed parser
shortcut also lost written truth in the formatter. Keep these forms
staged until side provenance survives parsing, formatting, watchdogs,
inversion and proof checks. No change to the approved spellings.

### Qualification

The unchanged browser suite passed the import action, persistence,
export, 20 legacy fixtures with 38 QEMU runs, and final AArch64 and RV64
checks. The separate Academy replay reached Volume II graduation. The clean
release after adding the counter check produced an identical HTML bundle
(SHA-256 `c2e4f0a6fbd4314af4c06c040c132a656e6e55653adadeb7be232548ec3bcde4`).
The intermediate and final builds also produced identical LLVM across
42 benchmark modules. The full candidate suite produced 41 matches
and three passes. Briev led 24 of 38 timed comparisons. The rest were
correctness-only, native or bridge checks.

The release warning inventory matched the baseline. Praetor warning-mode
scans of LLVM, HIR, reclamation, glue and tests retained existing source
diagnostics. The repository has not reached a warning-free baseline.
Kani was not run. Application qualification covers the frozen fixture,
not later Academy content or an upgrade to the promoted compiler.

The first quick gate rejected 16 stale IR skeletons. The only instruction
changes in these fixtures were the two frameless transfers in
`bool_to_str` in each module. To check the large diff independently,
start with each old pin, remove transfer calls immediately before pointer
returns only in functions without an enter call, then renumber each
`%tN` occurrence from one in module order as the existing normalizer does.
All 16 reconstructed files matched the new pins byte-for-byte, 32 calls
removed. The three skeleton tests passed with refresh disabled. The
complementary conformance sweep passed. With the same `.praetor.toml`,
the old and new diagnostic inventories matched after removing line numbers.
The counts were LLVM 573, HIR 149, reclamation 9 (a subset), glue 22 and
tests zero. These diagnostics remain unresolved.

The repeat quick gate passed 5,059 selected tests. The final full gate
passed 5,893 tests across 259 binaries with 26 skipped. No claim is made
about skipped tests or other targets. The runtime experiments and syntax
decisions above identify follow-up work.

### Runtime measurements

Both runs use clean release builds from source snapshots, the same
host and `BENCH_REPS=1 bash benchmarks/build_and_bench.sh --runtime`.
The baseline is `65776c5bf`. The candidate includes all compiler changes
in this wave. These are provisional single samples under concurrent
load. Use the correctness column to assess parity on these inputs.
No speedup or regression is inferred from this table alone.

| Program | Baseline Briev | C | Ratio | Candidate Briev | C | Ratio | Both checks |
|---|---:|---:|---:|---:|---:|---:|---|
| ring_buffer | 0.073836s | 0.107211s | 0.6886x | 0.080326s | 0.082331s | 0.9756x | MATCH |
| float_math | 0.048700s | 0.087461s | 0.5568x | 0.059152s | 0.103742s | 0.5701x | MATCH |
| float_math_nonzero | 0.163787s | 0.180327s | 0.9082x | 0.196115s | 0.214704s | 0.9134x | MATCH |
| sparse_dispatch | 0.051758s | 0.046609s | 1.1104x | 0.062858s | 0.049843s | 1.2611x | MATCH |
| print_loop | 0.034806s | 0.050718s | 0.6862x | 0.035579s | 0.061264s | 0.5807x | MATCH |
| nbody_newton | 4.954672s | 7.311011s | 0.6776x | 4.861474s | 7.340161s | 0.6623x | MATCH |
| nbody_newton_accel | 0.885204s | 0.131078s | 6.7532x | 0.942607s | 0.122625s | 7.6869x | MATCH |
| nbody_sqrt | 2.482563s | 3.327250s | 0.7461x | 2.871078s | 3.306700s | 0.8682x | MATCH |
| nbody_sqrt_idio | 1.844375s | 2.038808s | 0.9046x | 1.871277s | 2.054273s | 0.9109x | MATCH |
| fasta | 0.226594s | 0.292165s | 0.7755x | 0.251496s | 0.294294s | 0.8545x | MATCH |
| fannkuch_redux | 0.079661s | 0.054586s | 1.4593x | 0.058536s | 0.054789s | 1.0683x | MATCH |
| mandelbrot | 0.715126s | 0.645166s | 1.1084x | 0.715289s | 0.666921s | 1.0725x | MATCH |
| kalman_filter_runtime | 0.484925s | 0.523309s | 0.9266x | 0.465053s | 0.485345s | 0.9581x | MATCH |
| knucleotide | 0.210477s | 0.207160s | 1.0160x | 0.212717s | 0.218571s | 0.9732x | MATCH |
| cancel_math | 0.046826s | 0.060527s | 0.7736x | 0.048509s | 0.060762s | 0.7983x | MATCH |
| bit_clear | — | — | — | — | — | — | MATCH |
| queue_drain | 0.087848s | 0.073469s | 1.1957x | 0.102331s | 0.084341s | 1.2133x | MATCH |
| queue_drain_sym | 0.031097s | 0.052158s | 0.5962x | 0.033794s | 0.050117s | 0.6743x | MATCH |
| queue_drain_idio | 0.234933s | - | N/A | 0.220622s | - | N/A | PASS |
| stack_push_pop | 0.063657s | 0.067380s | 0.9447x | 0.071600s | 0.068475s | 1.0456x | MATCH |
| interval_step | 0.067329s | 0.067308s | 1.0003x | 0.060744s | 0.067987s | 0.8934x | MATCH |
| telemetry_stream | 0.150173s | 0.180651s | 0.8312x | 0.176566s | 0.196052s | 0.9006x | MATCH |
| pid_control | 0.358658s | 0.346174s | 1.0360x | 0.343121s | 0.381123s | 0.9002x | MATCH |
| matrix_pipeline | 0.295872s | 0.278098s | 1.0639x | 0.315465s | 0.307707s | 1.0252x | MATCH |
| accumulator_flush | 0.085476s | 0.138245s | 0.6182x | 0.099854s | 0.160026s | 0.6239x | MATCH |
| sweep_sparse | 0.185814s | 0.179439s | 1.0355x | 0.200679s | 0.196377s | 1.0219x | MATCH |
| sweep_mid | 0.172206s | 0.203888s | 0.8446x | 0.167961s | 0.186160s | 0.9022x | MATCH |
| sweep_dense | 0.361249s | 0.381125s | 0.9478x | 0.364297s | 0.396636s | 0.9184x | MATCH |
| sweep_arr | 0.365211s | 0.379432s | 0.9625x | 0.395781s | 0.410635s | 0.9638x | MATCH |
| series_converge | — | — | — | — | — | — | MATCH |
| global_lifetime | 0.058776s | 0.063901s | 0.9197x | 0.069788s | 0.078419s | 0.8899x | MATCH |
| deep_recursion | — | — | — | — | — | — | MATCH |
| arena_churn | 0.032992s | 0.084780s | 0.3891x | 0.040297s | 0.060213s | 0.6692x | MATCH |
| linked_list | 2.043673s | 1.779373s | 1.1485x | 1.876328s | 1.862509s | 1.0074x | MATCH |
| hash_ops | 1.020533s | 0.871312s | 1.1712x | 0.844252s | 0.769358s | 1.0973x | MATCH |
| hash_ops_idio | 0.797203s | 0.758333s | 1.0512x | 0.793870s | 0.782459s | 1.0145x | MATCH |
| enemy_swarm | 0.100948s | 0.114383s | 0.8825x | 0.101647s | 0.135955s | 0.7476x | MATCH |
| recommender | 0.013692s | 0.014293s | 0.9579x | 0.016255s | 0.016338s | 0.9949x | MATCH |
| ws_frame | 0.061616s | 0.057810s | 1.0658x | 0.061708s | 0.068487s | 0.9010x | MATCH |
| fsm_dispatch | 0.153332s | 0.168304s | 0.9110x | 0.182318s | 0.168992s | 1.0788x | MATCH |
| arena_bump | 0.355654s | 0.173497s | 2.0499x | 0.373563s | 0.177564s | 2.1038x | MATCH |
| spsc_ring | 0.186165s | 0.081691s | 2.2788x | 0.214674s | 0.094214s | 2.2785x | MATCH |
| bridge_glue | — | — | — | — | — | — | PASS |
| bridge_multi | — | — | — | — | — | — | PASS |


## Change history

- 2026-12-27T22:54:26+01:00 — Plan created before implementation.
- 27 December 2026, Europe/Amsterdam — Added the measured controls, proof boundaries, remaining experiments and qualification results.
