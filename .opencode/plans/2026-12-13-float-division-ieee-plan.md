# Float division is IEEE; integer division traps

**Date:** 2026-12-13
**Predecessors:** `2026-12-13-float-division-semantics-research.md` (the dated
regression, the leaked interpreter rule), `2026-12-13-division-gap-plan.md`
(measurements; the deferral experiment that failed and was reverted).
**Status:** plan. No code changed. Stage 0 can invalidate the SPEC wording, so it
runs first.

---

## 1. The decision this plan encodes

Trapping on division by zero is an **integer** guarantee: there the quotient is
undefined and the hardware faults for free. IEEE 754 **defines** float division
by zero (`±inf`, `NaN`). Briev's interpreter borrowed the integer rule for the
float domain (`src/interpreter/intrinsics.rs:1250`, `:1257`), the SPEC never
said so, and Rule 5 then obliged the backend to spend a compare and a branch on
every float division — measured at **3.2x** on `nbody_newton`, with the check
removed taking Briev from 2.04x slower than C to ~1.8x faster.

So: **float division is IEEE; integer division keeps its trap.** Safety does not
disappear — it moves from a per-operation branch to the place Briev already puts
obligations: contracts, proofs, and diagnostics.

## 2. Why this is the best of the available worlds

| property | how this design keeps it |
|---|---|
| benchmarks reach the ceiling | bare `fdiv` — no compare, so the algebra is free to simplify |
| no silent NaN | a *static* diagnostic where a division's divisor may be zero and its result feeds finiteness; `IsNaN#`/`IsFinite#` already exist for explicit probes |
| general, not a special case | every float division in every program; nothing knows about Newton iterations (Rule 23) |
| no speed keyword | IEEE is the default AND the fastest form, so no declaration is needed to win (Rule 2) |
| interpreter parity | the interpreter changes in the same commit — it is the reference, so it moves first (Rule 5) |
| optional strictness | authors who want Python-float semantics declare it, and pay only there (§5) |

## 3. Stage 0 — settle the precision claim before writing it down (1 h)

Open question from the last experiment: the fold `dsq / (0.5*dsq) → 2.0` happened
with **no fast-math flags on the IR**, linked with the harness's `-ffast-math`.
That contradicts SPEC's 2026-11-08 note ("link-time `-ffast-math` does not relax
emitted IR that lacks instruction fast-math flags"). One of the two is wrong, and
the SPEC text this plan adds must not inherit the error.

Experiment (on the emitted `.ll`, `opt -passes=instcombine -o -` vs a clang
`-O3 -flto` link, both with and without `-ffast-math`):

- does instcombine fold `fdiv X, (fmul 0.5, X)` with no flags on the ops?
- does the clang link do it when `-ffast-math` is absent?

**Decision rules, fixed before running:**
1. If the fold needs `-ffast-math`, SPEC's note stands and the harness's
   precision claim must be stated per link flag: "precise unless the program is
   linked with `-ffast-math`".
2. If the fold happens without it, the 2026-11-08 note is **wrong** and is
   corrected in the same commit — a stale precision claim is worse than none.
3. Either way, this plan's semantics (IEEE division) do not depend on the answer;
   only the SPEC's precision wording does.

## 4. Stage 1 — the language change (interpreter first)

1. **Interpreter** (`src/interpreter/intrinsics.rs`): delete the two float zero
   checks at `:1250` and `:1257`; keep the integer arm at `:1264` and the
   remainder arm at `:1274` unchanged. A float divisor of zero then yields
   `±inf`/`NaN`, as IEEE says.
2. **SPEC**: a normative sentence in the numeric section (the `approx`/`exact`
   neighbourhood, line ~127): *float division by zero is not an error; it yields
   IEEE-754 ±infinity or NaN. Integer division and remainder by zero raise
   `DivisionByZero`.* Plus the finiteness guidance (§5).
3. **Blast radius is already measured**: the only references to
   `DivisionByZero` outside the interpreter are `src/errors.rs` (the message) and
   `tests/_sd.bv` / `tests/fixtures/stdlib/pg_receive_gate.bv`, which mention the
   *string* "division by zero", not the float path. No fixture pins the float
   trap as language behaviour, so this is a semantics correction, not a test
   rewrite.

## 5. Stage 2 — the emitter

Remove the float zero-check at its three sites (`emit_expr.rs:1146`, `:2400`,
`:13176`). Integer division keeps whatever it emits today. Two arms (HIR and
AST) must change together — the HIR/AST byte-identity A/B is the gate that
proves it.

Then the safety that replaces the trap:

- **Static finiteness diagnostic**: in the typechecker's fact walk (where
  `PROVEN_GUARDS` is produced, `src/typechecker/mod.rs:5744`), for a float
  division whose divisor is *not* provably non-zero, emit a diagnostic when the
  result flows into a context that requires a finite value (a print of a Float, a
  cast to Int, a contract asserting finiteness). Zero runtime cost; it reports
  what the old trap would have killed on.
- **Explicit probes**: `IsNaN#`/`IsFinite#` already exist (`§17.4` intrinsics
  tier). Document the recipe — "if you want the old behaviour, assert
  `IsFinite#(r)`" — in the guide that covers numeric pitfalls.

The diagnostic starts as a **warning** (a check that fails a build on day one
would be a compatibility cliff) and is promoted to an error only by a separate,
disclosed decision.

## 6. Stage 3 — optional strict mode (declared, paid for where chosen)

An author who wants the old trap writes a modifier on the callable (`checked`, or
`trap` — name settled in PLAN), and the emitter restores the guard for divisions
in that callable only. This is an **ambiguity/semantic** declaration, never a
speed keyword: the default is already the fast form.

Deferred to the end on purpose. It is only worth building if, after Stage 1, some
program actually needs it; the gates in Stage 4 will show whether any does.

## 7. Stage 4 — gates (each with its disproof)

1. **IR**: a float division emits no `fcmp oeq … 0.0` and no `llvm.trap`; an
   integer division still does. Two arms, both asserted; disproof — re-adding the
   guard makes the first arm red.
2. **Interpreter**: `1.0 / 0.0` evaluates to `+inf`, `0.0 / 0.0` to `NaN`,
   `1 / 0` still raises `DivisionByZero`. Executed, not just parsed.
3. **Parity**: a fixture whose only difference is the divisor (zero vs non-zero)
   produces the same output under the interpreter and the compiled binary — the
   Rule 5 check that the two agree *after* the change.
4. **Diagnostic**: a program dividing by an unproven zero divisor into a print
   warns; one dividing by a proven non-zero divisor stays silent. Both arms, and
   a floor on the fixtures inspected.
5. **Benchmarks**: full runtime suite at `BENCH_REPS=1`, `benchmarks/RUNS.md` row,
   regenerated README table. Success criterion: **every float benchmark returns
   to its pre-2026-11-14 ratio** (nbody_newton ≈0.5–0.7x of C, i.e. Briev
   faster), not merely "improved".

## Invariants

1. **The interpreter moves first** (Rule 5); a backend-only change would make the
   reference disagree with every binary.
2. **The semantic default is also the fast form.** If reaching the ceiling ever
   requires a keyword, the default is wrong (Rule 2).
3. **No silent NaN**: removing the trap is only acceptable *with* Stage 2's
   diagnostic and the documented probe recipe. A speed win that hides a wrong
   answer is not a win.
4. **Integer semantics are untouched.** Division and remainder by zero keep
   raising; integer divides are cheap and the guarantee is free.
5. **Gates fail when the rule is removed** (Rule 27), with positive floors.
6. **The SPEC states what is implemented**, and Stage 0 corrects the precision
   claim rather than propagating it.

## Verification

Stage 0: the two fold experiments, recorded with their commands. Stage 1:
interpreter tests + SPEC diff. Stage 2: the IR gate, the parity fixture, the
diagnostic's two arms. Stage 4: the benchmark row and README regeneration.
Per commit: `bash scripts/gate.sh quick --timeout-seconds 3200`, release
`brievc` rebuilt before `ir_skeleton` (its freshness guard),
`praetor validate --warn --target` against the touched directories' baseline.

## Risks

| risk | mitigation |
|---|---|
| A program relied on the float trap | the diagnostic reports exactly those sites; the strict modifier (Stage 3) is the escape |
| NaN propagates silently into output | finiteness diagnostic at the print/cast boundary; `IsNaN#` recipe documented |
| The change hides in benchmarks only | gates 2 and 3 are execution and parity checks, not timings |
| HIR and AST arms diverge | the existing byte-identity A/B, plus one shared emission site |
| The `-ffast-math` precision claim is wrong | Stage 0 decides the wording before it is written |
| Benchmarks show a win but C still differs numerically | the harness's epsilon comparison already tolerates rounding; record the observed outputs in the results file |

## Out of scope

Integer division/remainder semantics, GPU/SPIR-V division (it follows whatever
the CPU arm decides, in a later wave), the `approx` flag set (settled: it licenses
`reassoc contract` only, and this plan needs no fast-math licence at all), and the
remaining 886 unattributed instructions in `main`.
