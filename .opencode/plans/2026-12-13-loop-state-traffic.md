# State traffic in the loop: the instruction-count gap

> **SUPERSEDED IN PART (2026-12-13, same day).** S1/S2 below were written from a
> whole-function memory census. The loop body itself is clean — the minimal-state
> design (`docs/architecture/minimal-state-and-purity.md`, implemented via
> `analysis/loop_carried.rs` → `destination_model.rs:1009`) already carries the
> state in phis. The measured gap is **divisions**: `main` has 118 `fdiv` against
> C's 7, plus 120 unconditional guards that also split basic blocks. See
> `.opencode/plans/2026-12-13-division-gap-research.md`. L1 below is refuted;
> keep this file for the method and the S0 experiment discipline, not the ranking.

**Date:** 2026-12-13 (revised the same day: measurement re-ranks the levers)
**Predecessor:** `.opencode/plans/2026-12-13-restore-loop-benchmarks.md`
(archaeology; H1/H3 refutation; commits `53fdab489`, `d25acea8c`, plan `75ebb96d6`).
**Status:** plan. No code changed.

---

## 1. What was measured (read-only, `nbody_newton`, current `main`)

| fact | value | source |
|---|---|---|
| Briev `main` machine instructions | **1469** | `objdump -d` |
| C `main` machine instructions | **648** | `objdump -d` |
| ratio | **2.27x** | - |
| measured time ratio | 2.04x | predecessor plan §3a |
| `phi` in `@main` | 32 | `.ll` |
| `load` / `store` in `@main` | 157 / 77 | `.ll` |
| `getelementptr … %state` in `@main` | 109 | `.ll` |
| division guards (`fcmp oeq` + trap block) | **120** | `.ll` |
| `%State` size | 204 B (`{i64 x8, float x33, i64}`) | `.ll` |
| non-load/store uses of `%state` | **3**, all *after* the loop | `.ll` |

**The instruction ratio and the time ratio agree (2.27 vs 2.04).** That is the
headline: this benchmark is not memory-latency bound and not vectorisation bound —
it simply executes ~2.3x the instructions. The plan is therefore about
instruction count, and `objdump` is a fast, honest proxy for progress.

## 2. The state pointer is pinned in memory by three calls at the end

`%state` is a **204-byte alloca** in `@main`, so `mem2reg`/`SROA` *could* turn it
into registers. It does not, because an alloca is promotable only when every use
is a load or a store, and three calls take its address:

```llvm
.cm_end_266:                                    ; <- after the loop
  %t2529 = call i64 @print_float(ptr %state, float %t2532)
  %t2533 = call i64 @put_char(ptr %state, i64 %t2535)
  %__flush = call i64 @stdout_flush(ptr %state)
```

They all run **after** the loop, yet the escape is function-wide: those three
uses cost 234 memory operations *per iteration* inside the loop, plus the 109
GEPs that exist only to address memory.

## 3. Two levers, ranked by measured weight

| lever | instructions in `@main` | share | removal is |
|---|---|---|---|
| **L1** state alloca unpromotable (157+77 mem + 109 GEP) | ~343 | **23 %** | an emitter change (remove the escape) |
| **L2** division guards (120 x `fcmp`+`br`+cold trap) | ~240 | **16 %** | proof consumption (Rule 25) |
| rest (casts, bounds, edge arithmetic, spill) | ~886 | 60 % | not yet attributed |

Removing both is ~583 instructions, taking `main` from 1469 to ~886 — still
1.37x C's 648. **A licence to expect ~1.4–1.6x on this benchmark, not parity.**
Saying that up front is the point: the remaining 886 needs its own investigation,
and guessing at it now would produce a plan nobody can verify.

### Why L1 first (and why it replaces the earlier "load reuse" plan)

The predecessor plan proposed caching state loads within a body. That is now
superseded: caching reads leaves the stores, the GEPs, and the anti-optimisation
barriers in place, while *removing the escape* makes the optimiser promote the
whole 204-byte object and delete all three at once, with no cache to invalidate.
Removing an obstacle beats maintaining a workaround for it.

## 4. Stages

### S0 - prove the ceiling on the actual IR, before touching Rust (~1 h)

Transform a copy of the emitted `.ll` (never the source), then re-link with the
harness's exact command:

1. **E1 (L1):** add `%state_tail = alloca %State` + one `memcpy` before
   `.cm_end_266` and retarget the three calls to it. Run
   `opt -passes=mem2reg,sroa,instcombine,licm` and count `load`/`store`/`getelementptr`
   in `@main`.
2. **E2 (L2):** delete the 120 division guards (branch straight to the division),
   and confirm the output is unchanged at a bound that crosses a print boundary.
3. **E3:** both together, linked with
   `clang -O3 -flto -march=native -ffast-math -fdata-sections -ffunction-sections`,
   timed interleaved against the current binary (5 runs).

**Decision rule, recorded before measuring:** if E1 does not remove at least half
of the 234 memory operations, the escape is not the blocker and S1 is abandoned.
If E2's output differs at any bound, L2 is wrong (a real divide-by-zero is being
masked) and it is dropped, not tuned.

### S1 - remove the escape (L1)

Two designs, in preference order:

- **S1a - one tail copy.** Emit `%state_tail` + a single `memcpy` before the
  first tail use of `%state`, and retarget every tail consumer to it. The three
  calls share one copy in source order, so their buffer interaction (put_char
  appends, flush drains) is preserved. The copy is `%State` bytes *once*, against
  ~234 memory operations *per iteration*.
- **S1b - move the stdout buffer out of state.** The buffer is runtime state, not
  program state; if it lived in the runtime, the print path would need no `%state`
  at all. Cleaner, but it touches the print ABI, the webstack flush records, and
  every `Print#` caller — a separate workstream, not this one.

Guard for S1a: the escape removal is only sound if nothing *reads* what the tail
calls wrote. That is checkable at emission (the tail is the program's last use) and
must be asserted, not assumed.

### S2 - division guards (L2)

The guard exists because Briev traps on divide-by-zero (interpreter parity). The
language already proves obligations; where the prover discharges `denom != 0` the
guard must not be emitted (AGENTS Rule 25: a discharged obligation is an
optimisation input — keep the source, elide the check). Newton's `dsq / dist` is
guarded by the `dsq > 0` fact already in the program, so a proof exists to
consume. Where no proof exists, the guard stays.

### S3 - gates (each lands with its disproof)

1. **Escape gate (IR property):** for a fixture whose state consumers are
   tail-only, `@main` must contain **zero** `load … ptr %state` inside the loop
   body, and the binary must still print the same bytes.
   Disproof arm: a fixture that reads state *after* the tail call must keep its
   loads (the copy must not be used to fake promotion where the value still flows).
2. **Guard gate (IR property + proof):** a division whose denominator is
   contract-proven non-zero emits no `fcmp oeq`; one whose denominator is
   unproven still emits it. Two arms, both required.
3. **Positive floors:** each gate asserts a minimum count of programs/loops
   inspected, so an empty sweep cannot pass.

## Invariants

1. **Instruction count is the metric, timing is the verdict.** `objdump` counts
   guide the work; only the interleaved A/B at one `BOUND` enters a results file.
2. **Semantics before speed.** Every stage runs `MATCH` at a print boundary before
   any timing. A stage that changes a digit is rejected.
3. **The experiment precedes the emitter.** S0's hand-edited `.ll` decides whether
   a lever is real; a refuted lever blocks its implementation.
4. **Unproven guards stay.** L2 elides only where a proof is discharged (Rule 25);
   deleting the source guard is never the optimisation, and is not allowed here.
5. **No cache where an obstacle can be removed.** L1 replaces the predecessor's
   load-reuse design; do not implement both.
6. **Gates fail when the rule is removed** (Rule 27), with a positive floor.

## Verification

S0: instruction counts and timings recorded in this file, before/after per variant.
S1/S2: `objdump` count + interleaved A/B + `MATCH`; `benchmarks/RUNS.md` row.
S3: both gate arms red before green. Per commit: `bash scripts/gate.sh quick
--timeout-seconds 3200`; release `brievc` rebuilt before `ir_skeleton` (its
freshness guard); `praetor validate --warn --target src/backend/llvm` against the
17-diagnostic baseline for the touched files.

## Risks

| Risk | Mitigation |
|---|---|
| The tail copy changes what a program observes (buffer writes discarded) | assert the tail is the program's last state use; S3 disproof arm |
| `mem2reg` still declines (alloca too large / GEPs non-canonical) | E1 measures it in an hour, before any Rust change |
| L2 masks a real divide-by-zero | two-arm gate; the unproven case keeps its guard; E2 checks output first |
| The 2.27x ratio is code shape, not count (different instruction classes) | the E3 timing is the arbiter, not the count |
| Worktree has another session's in-flight edits | measure only on a clean commit; never mix foreign edits into an A/B |

## Out of scope

The 886 unattributed instructions (next plan), the state ABI itself (`ptr %state`
stays), `arena_bump`/`spsc_ring` (classified structural), and any GPU/accel loop.
