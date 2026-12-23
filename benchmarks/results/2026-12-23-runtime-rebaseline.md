# Runtime re-baseline — 2026-12-23 (new host)

Clean detached worktree at `66e988357ad200f770b62183bd395f9b97a414ba`.
`cargo build --locked --release --bin brievc`; 
`BENCH_REPS=5 bash benchmarks/build_and_bench.sh --runtime`.

The host CPU changed after the 2026-12-22 table, so absolute times are not
comparable to earlier records. This table is the new same-host reference;
ratios are Briev / C and only ratios support cross-run triage. A separate
single-thread compiler-test process was intermittently active during part
of this run, so all ratios are provisional until a candidate is confirmed
with a quiet-host paired A/B. `series_converge` and `deep_recursion` hit
timer granularity (`0.000000s`) and are unresolved, not wins.

## Environment

- Host: Intel Xeon E5-2697A v4, 16 cores / 32 threads, Linux 7.3.5-2-cachyos x86_64
- rustc 1.94.1 (2026-03-25), clang 23.1.5, gcc 16.2.1, LLVM 21.1.8
- Compiler binary sha256: `82f9128761f4ccb6ab66c3f35b476ec5aa9c2daf54567d858debad815c40b96d`
- Settings: default BOUND=50000000, five samples, mean child user CPU via wait4,
  C reference `-O3 -march=native -ffp-contract=off`.
- Full log and metadata: `/home/randozart/.cache/briev-c-parity-2026-12-23/`
- Run ended: 2026-12-23T21:49:25+01:00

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

## DeepSeek/Caduceus read-only memos (not verified results)

- `opencode-go/deepseek-v4.1-flash` analyzed `hash_ops_idio` and the
  `arena_bump`/`spsc_ring` pairs. The dominant hypotheses were:
  - non-escaping 32-byte `(K,V)` tuple allocation in `hash_ops_idio`;
  - runtime `srem` in inlined map probes and i64 `occupied` columns;
  - per-iteration region enter/leave and tail-param allocas in `arena_bump`;
  - non-inlined `sring_push`/`sring_pop`, `Result` sret, and separate
    `is_ok`/`unwrap` in `spsc_ring`;
  - unfair capacity/occupancy mismatch in `hash_ops_idio` (C uses 2N/char,
    Briev uses N/i64), to be solved by fair controls, not weakening C.
- Memos are in `/home/randozart/.cache/briev-c-parity-2026-12-23/`
  (`answer-hashmap.txt`, `answer-arena-spsc.txt`).


## Correction and benchmark-validity audit (2026-12-23, post-commit)

The table above is the raw harness output and is not edited. Follow-up audit
found that several rows/columns need qualification before using them as a
C-parity target:

- **Winner column for the two zero-time rows is wrong.** `build_and_bench.sh`
  evaluates `bc <<<"$sum == 0 || $csum == 0"`; the local `bc` shim does not
  support `||` and returns an empty result on this host, so the guard is false
  and `series_converge`/`deep_recursion` were recorded as Briev wins. The
  externally corrected tally is **23 Briev wins, 17 C wins, 2 unresolved**.
- **`arena_bump` C reference has no observable work.** `arena_bump_c` contains
  no `malloc`/`free` and its hot loop is 10 instructions (`sum += i`): Clang
  removed the allocation and all backing-store writes because nothing observes
  them. The 6.90x ratio is not an allocator gap. The benchmark needs a
  symmetric post-loop checksum/observation on both sides before timing.
- **`hash_ops_idio` is structurally mismatched.** C uses `CAP = 2*N` and
  `char` occupancy; Briev HashMap uses capacity `N` and 8-byte `Int` occupancy.
  A direct IR A/B isolated the real compiler target: replacing the per-tick
  32-byte heap tuple materialization with stack/SSA storage changed a
  `BOUND=20M` run from 1.1151s to 0.3338s (3.34x within-Briev, identical
  output), close to the current C reference at 0.3258s. The alloca A/B is a
  compiler fix; the C reference still needs a matched-capacity diagnostic.
- **`queue_drain_idio` is compared to a counter-only C reference**
  (`queue_drain_sym_c.c`), so its ratio is not a queue-work comparison. Its
  output only prints `count`.
- **`linked_list` / `stack_push_pop` / `global_lifetime` correctness checks
  do not observe all advertised work**; the audit found asymmetric reclamation
  (C frees nodes, Briev does not in the timed binary), discarded popped values,
  or missing free-count observation. Verify and repair symmetrically before
  treating their ratios as wins.
- **`deep_recursion`, `series_converge`, `bit_clear`** are too short or folded
  for the timer/check; move to correctness-only or redesign with scaled
  observable work.
- `compare_output.py` accepts two empty streams, so an empty crash output can
  pass a correctness check; the harness also only records `ru_utime` (missing
  system/page-fault time) and does not record per-row geometry/flags.

These are benchmark-infrastructure findings, not language decisions. The
`hash_ops_idio` tuple-allocation fix remains a valid general compiler target;
the invalid/mismatched comparators are queued for repair/quarantine.


## Post-fix smoke validation (2026-12-24, provisional)

Single-sample harness checks at BOUND=5,000,000 after the benchmark-validity
and tuple-placement changes (not the formal 50M baseline; use only to confirm
the repaired workloads ran and matched):

| Benchmark | Briev | C | Ratio | Correct |
| --- | ---: | ---: | ---: | --- |
| hash_ops_idio | 0.084021s | 0.085129s | 0.9869x | MATCH |
| arena_bump | 0.049925s | 0.020655s | 2.4170x | MATCH |
| linked_list | 0.403609s | 0.202887s | 1.9893x | MATCH |
| stack_push_pop | 0.008586s | 0.006652s | 1.2907x | MATCH |
| queue_drain_idio | 0.024470s | n/a (native-only) | N/A | PASS |

`hash_ops_idio`'s C reference still uses capacity 2N and byte occupancy while
the Briev stdlib uses capacity N and i64 occupancy; a matched-capacity
diagnostic remains required before claiming C parity. `arena_bump`'s C
reference now performs real stores/checksum work, so its old 6.90x ratio was
invalid and the repaired ratio is C-favored.
