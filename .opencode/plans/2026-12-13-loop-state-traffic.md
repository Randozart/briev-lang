# State traffic in the loop: 157 loads per iteration

**Date:** 2026-12-13
**Predecessor:** `.opencode/plans/2026-12-13-restore-loop-benchmarks.md` (archaeology,
H1/H3 refutation, S3 evidence). Commits `53fdab489`, `d25acea8c`.
**Status:** plan. No code changed.

---

## 1. The measured fact

`nbody_newton`'s `@main`, counted over the emitted `.ll`:

| quantity | count |
|---|---|
| `phi` | 32 |
| `store` | 77 |
| `load` | **157** |

The SSA canonical loop already carries 32 values in phis. The state is *still*
read 157 times and written 77 times **per iteration**, i.e. roughly two reads for
every write — the loop re-reads slots it has already read in the same iteration.

Why the optimiser cannot fix it: every access is `load … ptr %state_N`, where the
base is the `ptr %state` **function parameter**. `mem2reg` promotes allocas, not
pointer arguments, so these loads survive `-O3 -flto` by construction. The only
levers are (a) carry more state in phis, (b) stop re-reading within a body, or
(c) declare less state.

## 2. Which lever to try first, and why

**(b) first.** It is the smallest change, it is local to emission, and the 2:1
load:store ratio is direct evidence that reads are repeated. A within-body reuse
of a state slot costs nothing semantically: a load of slot `s` may be reused until
a store to `s` (or an opaque call that could write state) intervenes. That is a
classic local value-numbering rule, and the failed outcomes are all visible as
wrong numbers.

(a) is the larger and more invasive lever (extend
`loop_engine/ssa.rs::emit_ssa_canonical_loop_setup`'s carried set), and it must
not be attempted until (b) is measured — if reuse alone recovers most of the gap,
the phi work is unnecessary risk.

(c) is an analysis question with a correctness cost (less in state = fewer
observable slots) and is out of scope here.

## 3. Stages

### S0 — name the slots (read-only, ~1 h)

For `nbody_newton`'s loop body, list which struct offsets are loaded and how many
times each, and which are *never stored in the loop* (read-only state is the
cheapest target: it is loop-invariant and LICM should already hoist it if the
pointer were `noalias`). Two outputs:

- a histogram `offset → (loads, stores)` for one iteration;
- the answer to "does LICM already hoist the read-only ones?" — if yes, the
  repeated loads are read-write slots and reuse must be store-aware.

### S1 — the reuse rule (emitter, gated)

Add a per-body, epoch-scoped map `slot → register` in `FunctionContext`:

- a state load records `(slot, epoch) → reg`;
- a store to a slot drops that slot's entry;
- an opaque call (one the emitter cannot prove does not write state) clears the
  map; the existing `body_epoch` already moves at body boundaries and calls.

Dropping on store and on opaque calls is what keeps it honest. Reusing a value
across a write is a wrong-number bug, not a slow-down, so the invalidation lives
next to the emission that writes, not in a name-keyed table maintained by hand
(Golden Rule 26: a fact keyed by name needs a lifetime; use the epoch that exists).

### S2 — measure, then decide on (a)

A/B on `nbody_newton` and one non-float benchmark (`hash_ops`, 1.17x), interleaved,
5 runs, same `BOUND`, `MATCH` at a print boundary. Only if the gain is small does
the phi-carrying work (a) get planned.

### S3 — the gate

A test that pins the property rather than the count: a fixture whose loop reads
the same state slot twice in one iteration must emit **one** load for two reads,
and a fixture that stores between the reads must emit **two**. Both arms are
required — the second is the disproof arm, and without it the test passes by
coding the bug in.

## Invariants

1. **Reuse never crosses a write.** A store to slot `s`, or a call the emitter
   cannot prove is state-pure, invalidates `s` (or the whole map). → the S3
   second arm fails if this is dropped
2. **Semantics first.** Every stage runs the benchmark's correctness check
   (`MATCH` at a print boundary) before any timing is recorded. → a stage that
   changes a number is rejected, not tuned
3. **One lever at a time.** No phi work until the reuse result is recorded. →
   the plan's S2 line carries the measured number
4. **The gate fails when the rule is removed** → disproof: disable the reuse map
   and the first S3 arm fails while the second stays green
5. **No timing without same-commit geometry** (AGENTS): one commit, one
   `BOUND`, both binaries.

## Verification

S0: offsets and counts recorded. S1: the reuse map plus a unit test on
invalidation. S2: interleaved timings + `MATCH`, and `benchmarks/RUNS.md` row.
S3: the two-arm test, red before green (the fix lands with its gate).
Per commit: `bash scripts/gate.sh quick --timeout-seconds 3200`,
`praetor validate --warn --target src/backend/llvm` (17 diagnostics is the
current baseline for the touched files — no new ones), release `brievc` rebuilt
before `ir_skeleton` (its freshness guard fails otherwise).

## Risks

| Risk | Mitigation |
|---|---|
| Reuse across a state write silently corrupts values | invalidation at the store site + the disproof arm; `MATCH` before timing |
| The map becomes another name-keyed struct that outlives its body | key on `(slot, epoch)`, cleared by `begin_function`, no provenance sets |
| Gains are real only for `nbody_newton` | measure a second, non-float benchmark before claiming a general win |
| Confounded by the concurrent worktree session | run the gate on a clean commit; never mix another session's in-flight edits into a measurement |

## Out of scope

Changing the state ABI (`ptr %state` parameter stays), `arena_bump`/`spsc_ring`
(classified structural in the predecessor plan), and any GPU/accel loop.
