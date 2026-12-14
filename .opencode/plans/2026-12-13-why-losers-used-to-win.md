# Why the losing benchmarks used to win — regression archaeology

**Date:** 2026-12-13
**Trigger:** the first generated README table
(`benchmarks/results/2026-12-13-runtime-suite.md`) shows **15 of 39 measured
benchmarks at or above parity with C**. Several of those used to win.
**Status:** research. No code changed. Every number below is from a committed
results file.

---

## 1. The losses, split into two populations

The historical runtime tables give a per-benchmark ratio timeline. Sorting the
current losers by it produces two classes that need different treatment.

### A. Regressions — these used to beat C

| benchmark | best recorded | 2026-12-13 | crossed |
|---|---|---|---|
| `sparse_dispatch` | **0.09x** (07-11), 0.73 (10-18), 0.74 (10-23) | 1.75x | between 10-23 and 11-30 |
| `bit_clear` | 0.40x (11-02), 0.75 (09-25) | 1.20x | between 11-02 and 11-30 |
| `nbody_newton` | 0.75x (07-11), 0.80 (09-25), 0.95 (11-02) | 2.04x | between 11-02 and 11-30 |
| `hash_ops` | 0.72x (11-02), 0.78 (09-25) | 1.17x | between 11-02 and 11-30 |
| `sweep_sparse` | 0.95x (10-23) | 1.32x | between 10-23 and 11-30 |
| `series_converge` | 1.00x (09-30, 11-30) | 1.60x | after 11-30 |
| `kalman_filter_runtime` | 0.92x (10-23), 0.99 (11-02) | 2.54x | at 11-30 (2.84) |
| `hash_ops_idio` | 1.02–1.07 (parity, all eras) | 2.76x | at 11-30 (2.74) |

**Eight benchmarks crossed inside one window: 2026-11-02 → 2026-11-30**, and three
of them crossed in the 11-30 run itself.

### B. Long-standing losses — these never beat C

| benchmark | best recorded | 2026-12-13 |
|---|---|---|
| `arena_bump` | 4.53x (10-23) | 7.77x |
| `spsc_ring` | 2.16x (11-30), 2.18 (11-02) | 2.53x |

These are **not** regressions: they were 4.5× and 2.2× behind at their best. They
need a different question — *is the C reference doing less work?* (`arena_bump` is an
allocator benchmark, `spsc_ring` an atomic ring: both areas where Briev's contract
machinery may add work the C version simply does not do). Chasing them as
"regressions" would waste the next leg.

One caveat on the headline: `sparse_dispatch` at **0.09x** (11× faster than C) is
exactly the shape the project's own rules flag as suspicious ("a too-good-to-be-true
time means the compiler folded dead code"). Treat 0.09 as *unverified*, not as the
target to restore; the credible baseline is its 0.73–0.74 from 10-18/10-23.

## 2. The window, and why it is hard

```console
$ git log --oneline --since=2026-11-02 --until=2026-12-01 -- src/backend/llvm/ src/analysis/ | wc -l
426
```

426 codegen/analysis commits. A linear bisect would need ~9 rounds × (build + 45
benchmarks × 5 reps) — the harness is not a cheap oracle. So the plan must narrow by
**construct**, not by commit.

## 3. Three hypotheses with commit evidence

The eight regressions are mostly **hot inner loops**:
`bit_clear`, `nbody_newton`, `kalman_filter_runtime`, `hash_ops`, `sweep_sparse`,
`series_converge`, `sparse_dispatch`. A regression pattern concentrated in hot loops
points at loop-level emission or at the attributes that license the optimiser, not at
correctness work.

**H1 — float fast-math scope narrowed.** PR #166 (`490e25a38`,
`fix/associative-fpmath-attr`) is inside the window and touches exactly the lever that
lets LLVM reassociate and vectorise float reductions. Three of the eight are float
workloads (`nbody_newton`, `kalman_filter_runtime`, `float_math_nonzero` at 1.02x).
*Prediction:* the emitted IR of `nbody_newton` reads `reassoc`/`contract` on fewer
float operations at 12-13 than at 11-02.

**H2 — the counter loop engine rewrite.** `7a9c2ad61` ("Preserve precise scalar float
results and verify every native golden") rewrites 45 lines of
`src/backend/llvm/loop_engine/counter.rs`, net −, and touches `helpers.rs` and
`intrinsics.rs`. A loop-engine change that favours verifiability over shape would show
up precisely in loop-heavy benchmarks.
*Prediction:* the 11-02 and 12-13 IR differ in the loop header/body shape for a
counter-dispatched benchmark, not in the arithmetic.

**H3 — attribute loss is the general mechanism.** Both H1 and H2 would manifest the
same way in the linked binary: fewer vector instructions, more scalar loads. That is
checkable **without** bisecting, by diffing `objdump -d` of the current and 11-02
binaries for one benchmark and counting `vmulps`/`vaddps`/`fmla`-class instructions.

H3 is the cheapest decisive experiment and should run first: if vectorisation is
intact, H1/H2 are wrong and the causes are elsewhere (instruction selection, register
pressure, or extra work such as contract guards).

## 4. How to test this without a 426-commit bisect

1. **Rebuild the 11-02 era** in the pinned baseline worktree
   (`../briev-compiler-baseline`, and per AGENTS rule 12b the lock is
   `benchmarks/BASELINE.lock`) or check out the 11-02 commit there. That worktree
   exists precisely for controlled A/B.
2. **Interleaved A/B on one benchmark** (`BENCH_REPS=5`, `LC_ALL=C /usr/bin/time -f %e`,
   or the harness's own timer), never a single run.
3. **Diff the LINKED binary**, not the `.ll` (project rule: `llc -O2`/raw IR does not
   reflect `-O3 -flto`): `objdump -d` counts of vector arithmetic, scalar loads, and
   call counts per benchmark.
4. **Only then** narrow the window: `git log` over `emit_expr.rs`/`loop_engine/`
   between the two eras, reading the removal plans (the window contains several
   documented mechanisms: tail-loop lowering 10-23, fpmath scope, struct ABI fixes).
5. **Report per benchmark**, because the eight need not share one cause.

## 5. What the numbers already say about priorities

- `nbody_newton` (2.04x) and `kalman_filter_runtime` (2.54x) are **float loops** — the
  largest absolute time costs in the suite (11.5 s and ~5 s per pass) and the most
  likely beneficiaries of H1/H3.
- `hash_ops_idio`/`hash_ops` (2.76x/1.17x) are **collections** — plausibly `At#`/`Plus`
  dispatch or a bounds/idempotence guard the C version lacks.
- `sparse_dispatch` (1.75x, from 0.73) is **indirect dispatch** — the case where
  contract guards or spill code would dominate.
- `arena_bump`/`spsc_ring` are **structurally behind** and should be classified as
  such, not chased.

## 6. Honest limits of this note

- Ratios across eras are not strictly comparable: the harness's default bound and
  repetition count have changed, and today's run uses `BENCH_REPS=1`. The *direction*
  and crossing dates are robust; the exact multiples are not.
- Two of the historical files (`2026-11-30-vulkan-*`) are GPU-focused reports whose
  tables happen to include runtime rows; I did not verify the conditions those rows
  were taken under.
- I did not run any new measurement for this note. Everything here is committed data
  plus commit metadata.
