# Restore the loop benchmarks — experiment first, bisect never

**Date:** 2026-12-13
**Predecessor:** `.opencode/plans/2026-12-13-why-losers-used-to-win.md` (timeline, the
eight regressions, the two structural losses).
**Status:** S1/S2 run 2026-12-13. H1's *mechanism* was real and is fixed; H1 as the
*explanation of the regression* is refuted. S3 has direct evidence now (§3a).

---

## 1. What the checks added to the archaeology

| Fact | Evidence |
|---|---|
| The 11-02 anchor is a named commit | `benchmarks/results/2026-11-02-runtime-no-regression.md:3` — `Commit: 96e92c3a` |
| The pinned pre-regression baseline exists | `../briev-compiler-baseline` at `42279aaf` (`compiler-baseline-2026-10-23-tail-loop`) |
| An A/B driver already exists | `benchmarks/compare_baseline.sh` — 5 runs, fails at >10% slower, **default `BOUND=500000000`** |
| **Nothing guards codegen shape** | `grep -rn "Rpass\|loop-vectorize"` over `tests/ scripts/ benchmarks/` returns **one comment** (`build_and_bench.sh:570`). No test asserts vectorisation, attributes, or loop metadata for any benchmark |
| The window is 426 codegen commits | `git log --since=2026-11-02 --until=2026-12-01 -- src/backend/llvm src/analysis \| wc -l` |

The last row is the reason this plan does not start with a bisect. 426 commits ×
(build + a 5-repetition suite) is days of machine time for a hypothesis that can be
tested in an hour.

**Note on `compare_baseline.sh`:** its default `BOUND=500000000` is 10× the harness's
50 M. Any A/B must pass the same `BOUND` to both sides or the comparison is between
different workloads.

## 2. Method: ablate the emitted IR, then attribute

The regression class is "hot inner loop got slower", and there are exactly two
mechanisms that produce it: the optimiser was denied a licence (attributes/metadata),
or the loop's shape changed (extra loads, guards, spills). Both are testable on the
**current** compiler, by editing the IR it emits — the project's own rule
(`AGENTS.md` "Performance Recovery Protocol" step 5) says to transform the actual
generated `.ll` before building anything.

### S1 — measure the current binary's instruction mix (30 min)

For `nbody_newton` (float loop, 2.04x) and `hash_ops_idio` (collection, 2.76x):

```console
$ bash benchmarks/build_and_bench.sh --runtime nbody_newton   # current binaries
$ objdump -d benchmarks/nbody_newton | grep -cE 'vmulps|vaddps|vfmadd'
$ objdump -d benchmarks/nbody_newton | grep -cE 'mulsd|addsd|mulss|addss'
$ objdump -d benchmarks/nbody_newton | wc -l
```

The three counts answer the question the whole plan turns on: **is the float loop
vectorised at all today?** If the vector count is ~0 while the C reference's is not,
that is the regression, and no attribution work is needed to know it.

### S2 — ablate the licence (the decisive experiment, ~1 h)

Take the current `.ll`, produce three variants of the hot loop's float operations,
link each with the harness's exact command
(`clang -O3 -flto -march=native -ffast-math -fdata-sections -ffunction-sections`),
and time them interleaved (5 runs each, `LC_ALL=C /usr/bin/time -f %e`):

| variant | change | decides |
|---|---|---|
| A | as emitted today | baseline |
| B | add `reassoc contract` to the float ops | **H1** (fpmath scope, PR #166 `490e25a38`) |
| C | add `reassoc contract nnan ninf` | whether a wider licence exists to reclaim |
| D | add `!llvm.loop.vectorize.enable` to the loop | the metadata half of H1 |

**Decision rule, recorded before measuring:** if B or C recovers ≥30 % of the gap to
the anchor, the loss is licence-driven and H2 dies. If no variant moves, the shape
changed (H2) and the next step is S3, not an attribute patch.

Correctness at a **print boundary** is checked on every variant before timing
(`MATCH` against the C output) — an ablation that changes the result is not a fix.

### S3 — if the shape changed, diff the loop, not the history

Only if S2 is flat:

- `git diff 96e92c3a..HEAD -- src/backend/llvm/loop_engine/` and
  `emit_expr.rs`, filtered to the mechanism the instruction mix implicated
  (extra loads → spill/depth; extra compares → a guard; no vectorisation → the
  loop's trip-count/alias facts);
- read the commit that removed the mechanism *and its plan* before restoring
  anything: the window contains tail-loop lowering (10-23), the fpmath scope
  (#166), the counter-loop rewrite (`7a9c2ad61`) and the struct-ABI fixes. A
  restoration that re-introduces the bug those fixed is a regression, not a win.

### S4 — anchor A/B for attribution (only after S2/S3 name a candidate)

Build `96e92c3a` in `../briev-compiler-1102` (a second worktree, so the pinned one
stays untouched), then

```console
$ BOUND=50000000 bash benchmarks/compare_baseline.sh nbody_newton
```

with the same `BOUND` on both sides, 5 runs. This confirms the size of the regression
under identical conditions rather than across files, and its per-benchmark scope.

### S5 — the durable gate (the real deliverable)

Every previous fix in this area rotted because **nothing tests codegen shape**.
Two arms, the cheap one per commit:

1. **IR property (per commit, milliseconds)** — `tests/float_loop_shape.rs`:
   compile a small float-reduction fixture to `.ll` and assert the properties the
   benchmarks depend on: the loop body's float ops carry the fast-math flags the
   language claims, and the loop carries vectorise metadata when eligible. A source
   fact (the language's fpmath policy) is asserted against the emission.
2. **Linked-binary shape (full gate, seconds)** — for the same fixture, link and
   assert the hot function contains at least N vector instructions. This is the arm
   that would have caught the regression regardless of its cause.

Both arms are deterministic; neither times anything.

### S6 — classify the structural losses, do not chase them

`arena_bump` (4.53x at best) and `spsc_ring` (2.16x at best) never won. One hour:
read both `.bv` and `_c.c` side by side and state whether the C reference does less
work (no arena bookkeeping, no idempotence proof for atomics). Record the answer in
the results file so the next session does not re-open it as a regression.

## 3a. What S1/S2 actually measured (2026-12-13)

### Result 1 - the licence gap was real, and wider than predicted

| check | before | after |
|---|---|---|
| float ops in `nbody_newton.ll` | 1592 | 1592 |
| ... carrying any fast-math flag | **0** | **779** (with `approx node`) |

Zero flags confirmed the hypothesis at its root: the CPU emitter had **no `approx`
consumer at all** - the declaration reached the GPU planner only. That is an
expressiveness-closure failure, now fixed (SPEC 2.4 emission note, `BUGS.md`
2026-12-13, gate `tests/float_licence.rs`).

### Result 2 - and it does not explain the benchmark losses

`nbody_newton`, precise vs `approx`, interleaved (10 M steps x 3):

| variant | runs (ms) | instruction mix |
|---|---|---|
| precise | 2152 / 2142 / 2243 | 103 vector, 488 scalar-fp |
| approx | 2183 / 2235 / 2298 | 103 vector, 488 scalar-fp |

**Identical codegen, +2% time.** Not one extra vector instruction appeared,
because the hot node is a *scalar recurrence* (Newton iterations over five bodies)
with loop-carried dependences - there is nothing to reassociate. `series_converge`
is the same shape (`x = last * 0.9999 + 0.0001`), and no float benchmark in the
suite contains an array reduction. **H1 and H3 are refuted as causes.**

### Result 3 - vectorisation is not the lever; memory round-trip is

A synthetic float fold (`foreach i in 0..bound { acc = acc + (i as Float) * 0.5 }`)
does vectorise under `approx` (0 -> 12 vector ops) and is **25% slower**:

| variant | runs at 200 M iterations (ms) |
|---|---|
| precise | 180 / 181 / 176 |
| approx | 220 / 228 / 230 |

The loop body round-trips its accumulator through memory every iteration
(`store i64 %t15, ptr %t20` ... `load float, ptr %t25`, `store float %t23, ptr
%t31`), so it is not arithmetic-bound and widening the arithmetic loses. This is
the first direct evidence for **H2**: what separates Briev's state machinery from
the C reference is per-iteration memory work, not instruction selection.

### Revised order of work

1. **S3 is now the main line:** classify the per-iteration traffic in one
   benchmark loop body - how many stores are state slots the optimiser cannot
   promote, and why (address taken? volatile? aliasing?). `emit_ssa_canonical_loop_setup`
   exists in `loop_engine/ssa.rs`; the question is whether the benchmark/fold path
   reaches it or falls back to slot traffic.
2. Then choose between promoting slots into phis (a loop-shape change) and
   accepting the traffic as the cost of the state model.
3. Drop the attribute half of the original plan: it is implemented and measured
   neutral. Keep the gate, which now pins the licence.

### Result 4 - the loop carries 32 phis and still does 234 memory ops per iteration

`nbody_newton`, `@main` (whole loop body, `awk` over the emitted `.ll`):

| quantity | count |
|---|---|
| `phi` | 32 |
| `store` | 77 |
| `load` | **157** |

So the SSA canonical loop *is* doing its job for the carried fields - and the
state is *still* re-read 157 times and re-written 77 times per iteration. The
ratio (~2 loads per store) says the loop reads the same state slots repeatedly
instead of keeping them in registers.

Why memory cannot be avoided by the optimiser: every state access goes through
the `ptr %state` **function parameter**. LLVM promotes *allocas*, not pointer
arguments, so no amount of `-O3` turns those loads into registers. The only way
to win them back is to carry more of the loop's state in phis (the machinery
`loop_engine/ssa.rs::emit_ssa_canonical_loop_setup` already builds) or to shrink
the per-iteration working set so fewer slots are touched.

This is the concrete S3 target: **157 loads per iteration is the benchmark gap**,
and it is a property of the state model's ABI, not of instruction selection or
fast-math.

## Invariants

1. **A refuted hypothesis blocks its fix.** If S2's variants recover <30 % of the
   gap, H1 is recorded as refuted and no attribute patch is written. →
   the results file states the measured recovery; the commit that would have
   implemented H1 does not exist
2. **Every restoration is A/B-proven at equal geometry.** `compare_baseline.sh` with
   an identical `BOUND`, 5 runs, the >10 % threshold; a single run is not evidence. →
   the results file records both arms
3. **No ablation ships as a fix.** A hand-edited `.ll` variant is an experiment; the
   mechanism must be emitted by the compiler, and the source-level gate (S5) must see
   it. → `float_loop_shape_matches_the_language_policy`
4. **Correctness precedes the number.** Every variant and every candidate fix prints
   the same output as C at a bound that crosses a print boundary. →
   the harness's `MATCH` column plus the fixture's golden
5. **The gate fails when the property is removed.** → disproof: strip the
   fast-math/vectorise flags from a copy of the `.ll` and watch
   `float_loop_shape_matches_the_language_policy` fail
6. **Structural losses are classified, not chased.** → a recorded sentence in the
   results file for `arena_bump`/`spsc_ring`

## Verification

S1: instruction counts recorded in the results file (a count, not an adjective). S2:
interleaved timings + `MATCH` for every variant. S4: `compare_baseline.sh` output.
S5: the new test red before the fix and green after (the fix lands with its gate).
Per-commit: `bash scripts/gate.sh quick --timeout-seconds 3200` for any `src/` change,
`praetor validate --warn --target` on the changed directory, `rustfmt --check`.

## Risks

| Risk | Mitigation |
|---|---|
| The ablation "fixes" by changing semantics (faster but different result) | `MATCH` at a print boundary is a gate, not a note |
| The anchor A/B is confounded by 426 commits | S4 is attribution only; S2 decides the mechanism first |
| A restored mechanism re-introduces the bug it was removed for | read the removal plan; the restoration is an emitter change with its own test |
| The gate codifies an accident (asserts a specific instruction) | assert the *property* (float ops carry the flag; loop carries metadata), with the binary arm as a count floor |
| Time is spent on `arena_bump`/`spsc_ring` | S6 caps it at one hour and records the classification |

## Out of scope

GPU/accel benchmark families, `nbody_newton_accel`'s timeout (separate BUGS entry),
and any change to the C references — the C programs are the fixed point.
