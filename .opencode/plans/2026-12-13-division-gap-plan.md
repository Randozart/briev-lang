# Closing the division gap: licence, then proof-consumed checks

**Date:** 2026-12-13
**Predecessors:** `.opencode/plans/2026-12-13-division-gap-research.md` (the
measurements and the refutation of the state-traffic theory),
`2026-12-13-restore-loop-benchmarks.md` (archaeology).
**Status:** S0 RUN 2026-12-13 — decisive, and it refutes the licence half of this
plan. The lever is the **guard**, not fast-math. Results in §3a; the plan below
is superseded from §4 onward.

---

## 1. What is established

| fact | value | where |
|---|---|---|
| Briev `fdiv` in `main` (`nbody_newton`) | **118** | `.ll` `.cm_body` |
| C `divss/divsd` in `main` | **7** | `objdump` |
| division guards (`fcmp oeq` + `br` + trap) | **120** | `.ll` |
| instructions: Briev / C | 1469 / 648 (2.27x) | `objdump` |
| time ratio | 2.04x | predecessor plan §3a |
| state traffic in the loop body | **none** (phis) | research note §1 |

The loop is *division-bound relative to C*: C's `-ffast-math` collapses
`dsq / (0.5 * dsq)` to `2.0`, deleting both the division and its guard. Briev's
precise semantics forbid that, and its guard is unconditional.

Two levers, with a known interaction:

- **L-A (licence)**: `approx` currently emits `reassoc contract`. Folding through
  a division needs **`arcp`** (reciprocal) — without it the algebra cannot move.
- **L-B (proof-consumed check)**: `emit_expr.rs:1135-1160` (HIR) and the AST arm
  at ~2182 emit a guard for *every* float division, with no proof query. Where the
  prover knows `den != 0`, the guard is dead weight and also splits basic blocks
  mid-arithmetic (an SLP/FMA barrier).

They interact: a folded division deletes its own guard, and an elided guard
unblocks the optimiser. Hence §4's 2x2 before either is implemented.

## 2. The precedent to copy

`src/typechecker/mod.rs:8924 eliminate_proven_guards` already consumes proofs:

- a `proven: HashSet<(fn_name, ordinal, cond)>` produced by the typechecker;
- a pre-backend rewrite (`lower_guards`) that removes proven-dead guards;
- **`BRIEV_PROOF_LEDGER=1`** prints `family=guard proven=N lowered=M unconsumed=K`
  and records each unconsumed proof via `proof_engine::ledger::record`;
- gate: `src/backend/llvm/tests.rs:2227 proven_guard_is_elided_from_ir`
  (asserts no `guard.then` **and** no `llvm.trap`).

Division-check elision is the same shape with a different family. That machinery —
including the unconsumed-proof census — should be reused, not reinvented.

## 3. Stage 0 — the 2x2 that decides everything (~1 h, no Rust)

Hand-edit a copy of the emitted `.ll`; link with the harness command
(`clang -O3 -flto -march=native -ffast-math -fdata-sections -ffunction-sections`,
plus `lib/runtime/briev_rt.c`); time interleaved at one `BOUND`, 5 runs; check
output before timing.

| variant | guards | float flags | expectation |
|---|---|---|---|
| A | as emitted | `reassoc contract` | baseline |
| B | removed | `reassoc contract` | guards alone ≈ 15 % |
| C | as emitted | `reassoc contract arcp nsz` | ≈ A (blocks are opaque) |
| D | removed | `reassoc contract arcp nsz` | the ceiling, ≈ C-equivalent |

Metrics per variant: `fdiv`/`divss` count in the linked binary, total `main`
instructions, guard count, and the interleaved time.

**Decision rules, fixed before running:**
1. If **D** is not within ~10 % of the C reference, the algebraic explanation is
   wrong: stop, record the refutation, do not implement L-A.
2. If **C ≈ A** but **D ≪ B**, the guard is confirmed as an optimisation barrier
   and L-B is a prerequisite for L-A's effect.
3. If **B ≈ A**, guards are cheap in isolation and the licence is the whole story.
4. If **D** diverges from C's output at the tested bound (beyond the harness's
   epsilon), `nsz` is too strong a licence for this program and only `arcp` is
   proposed.

## 3a. S0 results (2026-12-13, /scratch/nbo2, harness link flags)

Hand-edited from the emitted `nbody_newton.ll` (240 `fdiv`, 240 guards in the
module), linked with the harness command, interleaved, `BOUND=10,000,000`.

| variant | guards | flags | `div` in `main` | insns in `main` | runs (ms) | vs today |
|---|---|---|---|---|---|---|
| A today | yes | none | 118 | 1464 | 2174 / 2331 / 2227 | 1.00x |
| **B** | **no** | none | **22** | **669** | **713 / 674 / 705** | **3.2x faster** |
| C | yes | `+ arcp nsz` | 110 | 1425 | 2356 / 2367 / 2286 | 0.96x (slower) |
| D | no | `+ arcp nsz` | 12 | 788 | 1033 / 953 / 1003 | 2.25x faster |
| C ref | n/a | `-ffast-math` | 7 | 648 | 1181 / 1094 / 1503 | 1.8x slower than B |

Outputs at `BOUND=5000`: **A and B byte-identical** (`-0.169145525`); C
`-0.169144988`; D `-0.169145554`; C reference `-0.169143915`.

### What this establishes

1. **The guard was the entire gap.** Removing it takes `main` from 1464 to 669
   instructions — matching C's 648 — and the time from ~2.24 s to ~0.70 s, i.e.
   Briev then runs **1.8x faster than the C reference** at the same bound.
2. **The algebraic licence is not the lever, and is harmful here.** C (flags
   only) is *slower* than today; D (flags + no guards) is worse than B. So `arcp`
   buys nothing and costs instruction count: the fold B benefits from happens
   without any fast-math flag once the branch stops pinning the divisor.
3. **Why the guard blocks everything**: `fcmp oeq %den, 0.0` + a branch makes the
   divisor an observe-and-branch value, which pins the division's operands and
   prevents `x / (0.5*x)` from being simplified. Remove the branch and the
   arithmetic collapses — with no precision licence required, because the
   simplification B performs is exact for the values the program actually has
   (and A/B agree bit-for-bit).

**Consequence: §4 and §5 below are withdrawn.** Do not widen `approx`; the
measured result says it costs performance. The plan's Stage 1 becomes §6a.

## 4. WITHDRAWN — widen the `approx` licence (refuted by §3a)

Change `FloatLicence::flags()` (`src/backend/llvm/context.rs`) from
`" reassoc contract"` to the agreed set, then:

- SPEC §2.4's emission note states exactly which flags `approx` carries and what
  the author accepts by writing it (rounding from reciprocals is the material
  consequence of `arcp`);
- `tests/float_licence.rs` gains an arm pinning the full flag set, and the
  disproof arm stays (flags absent for the precise default and for `exact`);
- the benchmarks that *want* the licence declare it in their own source
  (`approx node simulate`) with a comment naming the rounding it permits. This is
  the author's intent, not a compiler special case — and the C reference is
  compiled `-ffast-math`, so declaring it makes the comparison symmetric rather
  than favourable to C.

Note the AGENTS constraint: this is an *ambiguity* keyword licensing a numeric
result, never a strategy keyword that carries the win by itself. If a reader
could reach the same speed without declaring anything, the default is wrong —
but here the default (precise) is deliberate and the declaration is the author's
accuracy/speed trade.

## 5. WITHDRAWN — the `arcp` decision (no longer needed)

`arcp` permits `x / y` → `x * (1/y)`, and `1/y` is not always exactly representable,
so results change in the last bit. Three options:

| option | flags for `approx` | consequence |
|---|---|---|
| **A (minimal)** | `reassoc contract` (today) | no change; nbody keeps its 118 divisions |
| **B (recommended)** | `reassoc contract arcp` | licenses the Newton-algebra fold; last-bit changes only where the author wrote `approx`; `nnan`/`ninf` stay *unclaimed*, so NaN/inf behaviour is untouched |
| **C (aggressive)** | `arcp nsz reassoc contract afn` | also permits flushing signed zeros and approximate functions — more speed, more divergence; `nsz` only if §3's variant D shows it is needed |

Recommendation: **B**, and add `nsz` only if the 2x2 shows it buys something
measurable. `fast` (the whole set) is not proposed: it claims `nnan ninf`, which
no `approx` author has agreed to.

## 6a-RESULT. §6a was implemented and measured — and it refuted its own premise

Built as designed (check buffer, per-statement whitelist, one branch per run,
`debug_assert` at body boundaries), compiled `nbody_newton`, measured:

| build | guard branches in `main` | `fcmp` in `main` | `div` in `main` | insns | runs (ms) |
|---|---|---|---|---|---|
| before | 120 | 120 | 118 | 1464 | 2174 / 2331 / 2227 |
| **deferral** | **22** | 120 | 110 | 1448 | 2183 / 2153 / 2174 |
| variant B (no checks at all) | 0 | 0 | 22 | 669 | 713 / 674 / 705 |

**Deferral bought ~3% — noise — while removing 98 of 120 branches.** The output
stayed byte-identical (`-0.169145525`).

### The premise was wrong: the barrier is the `fcmp`, not the branch

§6a assumed the *branch* pinned the divisor. It does not: a `fcmp oeq %den, 0.0`
**observes `%den` by itself**, so `x / (0.5*x)` cannot be collapsed no matter
where the branch goes. Variant B's 3.2x came from deleting the compare too.

### Consequence for the plan

1. **Deferral is not worth its risk.** ~3% against a new cross-statement
   invariant in a trap path. The change was implemented, measured and reverted
   (`src/backend/llvm/{context,emit_expr,loop_engine/counter}.rs` back to
   pristine; build clean).
2. **The only measured path to the win is eliminating the compare** — which
   requires a proof (§6b), because the interpreter is the reference and an
   unproven elision would print `NaN` where it raises `DivisionByZero`.
3. **A third option is now visible and untested**: check a *base* divisor once
   instead of each derived one. In `nbody`, all of a pair's Newton divisors are
   functions of `dsq`; one `fcmp oeq dsq, 0.0` per pair (10 instead of 120)
   would leave `0.5*dsq` unobserved, so the fold could proceed — but it needs a
   proof that `dsq != 0 ⇒ every derived divisor != 0` (true for normal values,
   false for subnormals where `0.5*dsq` may underflow to zero). That is a
   proof-shaped question, and it belongs in §6b's producer, not in this section.

**Status of the arc:** the mechanism is understood and measured; the lever that
works (no compare) needs a proof, which `nbody_newton` does not supply on its
own. That is the honest end state of the experiment.

## 6a. Stage 1 (NEW, replaces §4/§5) — defer the trap check, keep the trap

The guard is emitted per division at `emit_expr.rs:1135-1160` (HIR) and ~2182
(AST). §3a says its cost is not the compare but the **branch inside the
arithmetic**: it pins the divisor, so nothing after it can be simplified.
Deferring the *branch* while keeping the *check* recovers the win without
touching semantics.

### Design

- `FunctionContext` gains `pending_div_checks: Vec<String>` — registers holding
  `den == 0.0` for divisions emitted since the last flush.
- A division emits, inline and unsplit:
  `%z = fcmp oeq <ty> %den, 0.0`, pushes `%z`, then `%r = fdiv ...`.
- `flush_div_checks(out, indent)` ORs the pending flags and emits **one**
  `br i1 %any, label %divtrap, label %divcont` + trap block, then clears.

### When to flush — a whitelist, so the failure mode is conservative

Deferral is allowed only across a run of **pure `let`/`Assign` statements**.
Every other statement kind flushes *before* it is emitted:

| statement | reason |
|---|---|
| `Print#`, syscall, FFI/`frgn` call, `asm` | observable — a trap must fire first |
| `Guarded` / `when` / `match` / loops | control flow splits the block anyway |
| `term`, `endprogram`, `Return`, `break` | leaves the region |
| anything not on the whitelist | default: flush |

Plus a flush at the end of every body segment the emitter owns (notably the
countable/SSA loop body, before the latch) and in `begin_function`.

Because the whitelist defaults to flushing, a statement kind nobody considered is
**safe**, only slower — the opposite of the usual hazard. Enforce the invariant
with `debug_assert!(self.fun.pending_div_checks.is_empty())` at every function
boundary, so a missed flush fires in tests rather than in the field (Rule 27's
"assert in the decided code path", not a census beside it).

### Semantics

Unchanged guarantee, moved position: an integer/float division by zero still
traps. What changes is that no observable effect may occur between the division
and its flush — which the whitelist guarantees, since only side-effect-free
arithmetic is deferred across.

### Gates (three arms, each with a disproof)

1. **IR**: three divisions in one run of `let`s emit **one** check branch, not
   three. Disproof: remove the buffer → the count goes to three.
2. **Semantics, executed**: a program dividing by zero in a `let` and then
   printing must print **nothing** and die — i.e. the trap still precedes the
   observable effect. This is the arm that protects the design.
3. **Positive floor**: the same fixture with the trap intact must terminate with
   a trap signal (not exit 0), so an accidentally-deleted check cannot pass.

### Expected result (a prediction to test, not a claim)

B removed the checks entirely (3.2x); deferral keeps 120 compares and 1 branch
per iteration, so expect a large but smaller win — **measure it, do not quote
B's number**. If deferral lands within a few percent of B, the compares are free
and the trap guarantee costs nothing at runtime.

## 6b. Stage 2 — resolve at compile time where a proof exists (now concrete)

The question "should the guard not be resolved at compile time?" has a yes, a no,
and a mechanism. The mechanism is already wired for guards:

- the **producer** is the typechecker's own inference walk: for
  `when !(cond) { trap; }` it calls `prove_with_constants(inner, ctx)` against
  `ctx.known_facts` and records `(fn, guard_ordinal, cond)` in `PROVEN_GUARDS`
  (`src/typechecker/mod.rs:5744-5762`);
- the **consumer** is a post-check rewrite, `eliminate_proven_guards` (l. 8924),
  which deletes those guards before either emitter sees them;
- **`BRIEV_PROOF_LEDGER`** prints `family=guard proven/lowered/unconsumed`, so a
  proof no site consumes is visible;
- **`ctx.known_facts`** is populated from guards (`facts_of(cond)`), which is
  exactly how bounds-checked reads are already discharged.

Note for the next reader: `audit_guard_condition` (l. 4975) is **not** the
producer — it is `BRIEV_AUDIT_GUARDS`-gated and only prints. The real insert is
in `infer_statement`.

### Design: a second family, same shape

- **Producer**: in the `Expr::BinaryOp(Div, l, r)` inference arm, when both sides
  are float-typed, call `prove_with_constants(ne(r, 0), ctx)`. On `Proven`,
  record the site. (Integers are out of scope: the hardware faults and the
  interpreter's rule differ; floats need the explicit check.)
- **Consumer**: a post-check rewrite mirroring `lower_guards`, turning a proven
  division into the **disclosed intrinsic call** `Div#(l, r)` — the `#` marks
  special treatment (Rule 3), and `template_for_op("Div", …)` already emits a
  bare `fdiv` with no guard. Rewriting the AST (not the IR) means **both emitter
  arms agree by construction** — no second decision site, so the HIR/AST
  byte-identity gate stays green.
- **Safety of the rewrite**: `/` widens operands (`conv_l`/`conv_r`) before
  `fdiv`; `Div#` emits `fdiv` at the operands' own type. So the rewrite is
  restricted to sites whose operands already carry the divided type, and an
  A/B byte-identity test on a fixture proves `Div#` == `/` minus the guard. If
  the intrinsic cannot be parsed in source position, that is checked first — it
  decides between the `Div#` rewrite and a HIR `NodeId` marker (`src/hir/expr.rs:31`
  gives HIR expressions stable ids; the AST opt-out suite would then keep its
  guards, recorded as a known divergence).
- **Census**: `family=division` in `BRIEV_PROOF_LEDGER`, plus a row in
  `docs/plans/2026-10-26-proof-consumption-ledger.md`.
- **Gates**: (1) a divisor under a proven `x > 0` emits no `fcmp oeq` and no
  `llvm.trap`; (2) an unproven divisor still emits both; (3) the floor counts
  one fixture of each, so an empty sweep cannot pass.

### What this does *not* fix

`nbody_newton` has no proof available: `dsq = dx²+dy²+dz²` may be zero when two
bodies coincide, and IEEE then gives `0/0 = NaN` while the interpreter raises
`DivisionByZero`. Eliding that check would make the native binary diverge from
the reference. So for this benchmark the compile-time route is closed until the
author states the invariant (a contract); the **3.2x comes from §6a's deferral**,
which keeps the check and only moves the branch.

### Order of work

1. §6a deferral — measured, proof-free, helps every program with divisions.
2. §6b producer + rewrite — helps only where a proof exists, but then removes the
   check *and* unblocks the arithmetic (a guard is what licenses the fold).



Independent of the licence, and worth having on its own (it helps every program
with an explicit guard, which nbody does not have):

- **Producer**: extend the typechecker pass that produces the `proven` set to also
  emit `family=division` obligations of the form `(fn, ordinal, "denominator != 0")`,
  discharged from the same facts (guards, loop bounds, call post-facts, contracts).
- **Consumer**: a pre-backend rewrite marks those division sites, and the emitter
  skips the guard for exactly those; all others keep it. Because the emitter has
  two arms (HIR at `emit_expr.rs:1135`, AST at ~2182), both must read the same
  decision — a single frontend fact, consumed twice.
- **Census**: reuse `BRIEV_PROOF_LEDGER` with `family=division` and its
  `unconsumed=` count, so a proof that no site consumes is visible rather than
  silent (the exact failure mode that left `approx` unimplemented for a month).
- **Gate**: two arms in the style of `proven_guard_is_elided_from_ir` — a
  division under a proven `x > 0` emits no `fcmp oeq`; one without a proof still
  emits it. Floor: the fixture set must contain at least one of each, asserted.

## 7. Stage 3 — measure and record

Re-run the runtime suite (`BENCH_REPS=1`), append the `benchmarks/RUNS.md` row via
the harness, regenerate the README table (`scripts/readme_benchmarks.py`), and
record in this plan: divisions before/after per float benchmark, and the timing
with its geometry. No number enters a results file without a same-commit
correctness check (`MATCH` at a print boundary).

## Invariants

1. **The experiment precedes both levers** (§3). A refuted lever blocks its
   implementation, and the refutation is recorded with the measured numbers.
2. **Precision is the default and is never silently traded.** Only an author's
   `approx` widens it; the precise default emits byte-identical IR (19 IR pins
   must not move).
3. **A guard is elided only against a discharged proof** (Rule 25), never because
   the emission site is hot. Unproven divisions keep their check.
4. **Every proof family has a named consumer and a census.** `family=division`
   appears in `BRIEV_PROOF_LEDGER` with `unconsumed`, and the ledger row in
   `docs/plans/2026-10-26-proof-consumption-ledger.md` is added in the same commit.
5. **Gates fail when the rule is removed** (Rule 27): disabling the elision makes
   the proven arm red; removing the licence flags makes the licence arm red.
6. **Positive floors**: the gate asserts both arms were exercised, and the census
   asserts a minimum number of sites inspected.

## Verification

§3: a table of per-variant `fdiv` counts, guard counts, instruction counts, and
interleaved times, recorded in this file. §4: `tests/float_licence.rs` +
`scripts/gate.sh quick`. §6: the two-arm IR test + the ledger census. §7: the
harness register row and the regenerated README. Per commit: release `brievc`
rebuilt before `ir_skeleton` (freshness guard), `praetor validate --warn --target
src/backend/llvm` against its 17-diagnostic baseline.

## Risks

| risk | mitigation |
|---|---|
| `arcp` makes a program's output differ from the interpreter | the interpreter is the reference *for precise* code; an `approx` callable is exempt by declaration, and the licence is disclosed in SPEC. Check the parity harness for `approx` fixtures |
| Eliding a guard hides a real divide-by-zero | the proof is the only elision criterion; the unproven arm of the gate keeps its trap |
| Two emitter arms diverge (HIR vs AST) | one frontend decision consumed twice, and a byte-identity A/B on a fixture (the repo already gates HIR/AST equality) |
| The benchmark suite is 45 × 5 reps ≈ 2 h | `BENCH_REPS=1` (~26 min) for iteration; a full run only for the recorded result |
| Another session is editing this worktree | measure only on a clean commit; never mix foreign edits into an A/B |

## Out of scope

The 886 remaining unattributed instructions in `main` (next plan), integer
division guards, the state ABI, `arena_bump`/`spsc_ring` (structural), and any
GPU/accel loop. Also excluded: changing the interpreter's division semantics —
the trap stays; only redundant checks disappear.
