# The float benchmarks regressed on 2026-11-14 — by design, unmeasured

**Date:** 2026-12-13
**Mode:** RESEARCH. No code changed. Written after the owner's challenge: *"we
managed to have fantastic benchmarks in the past"* — which is correct, and this
note explains why, with dates.
**Supersedes:** the "needs a proof" framing at the end of
`2026-12-13-division-gap-plan.md` §6a-RESULT. That framing was wrong: the
benchmarks did not lose to precision. They lost to a **check added for
interpreter parity**, and the parity it enforces is an interpreter choice the
SPEC never mandates.

---

## 1. The regression has a commit, a date, and a reason

```console
$ git log --oneline -S "fcmp oeq" -- src/backend/llvm/emit_expr.rs
052cf5e03 HIR fidelity: close 4 Other gaps + port div/0 to HIR path   2026-11-15
3a2fea32f fix(llvm): Float div/0 traps in native codegen — matches …  2026-11-15
b378ddf68 fix(llvm): emit zero-check for Float div — matches interp…  2026-11-14
```

`b378ddf68` (2026-11-14) adds, before every float division:

```llvm
%cmp = fcmp oeq <ty> %denom, 0.0
br i1 %cmp, label %divzero, label %divcont
divzero: call void @llvm.trap(); br %divcont
divcont: <the fdiv>
```

Its message gives the motive and records **no measurement**:

> Interpreter is the reference. fdiv by zero was silently producing NaN in native
> codegen while the interpreter raises RuntimeError::DivisionByZero.

Cross-check against my earlier archaeology
(`2026-12-13-why-losers-used-to-win.md`): the float benchmarks crossed from
winning to losing **between the 2026-11-02 and 2026-11-30 runtime runs** —
nbody_newton 0.95 → 1.85, kalman 0.99 → 2.84, hash_ops_idio ~1.05 → 2.74. The
2026-11-14 commit sits inside that window. The "fantastic benchmarks" were real;
they ended twelve days before that run.

## 2. The parity it enforces is an interpreter choice, not a spec mandate

`src/interpreter/intrinsics.rs:1250` and `:1257`:

```rust
if let (Some(fa), Some(fb)) = (fa, fb) {
    if fb == 0.0 {
        return Err(RuntimeError::DivisionByZero);
    }
    ...
}
```

The interpreter raises `DivisionByZero` for **float** divisors too. Nothing in
`spec/SPEC.md` states that: the two hits for "division by zero" are a `term Err`
example (§ line 1326) and a constant-folding note (line 2599). So the language's
float semantics are **defined by the interpreter's implementation**, and Rule 5
("the interpreter is the reference") then made the backend pay for it.

That is the anomaly worth naming. C, Python (floats), Julia, Go and Rust all give
`±inf`/`NaN` for float division by zero; trapping is what most languages do for
*integers*. Briev chose the strict form for both, and the backend paid with a
branch — and, as measured, far more than the branch.

## 3. Why the check costs 3.2x, restated correctly

| variant | guards | `fcmp` | `div` in `main` | insns | runs (ms) |
|---|---|---|---|---|---|
| as emitted | 120 | 120 | 118 | 1464 | ~2.24 s |
| branches deferred (built, measured, reverted) | 22 | 120 | 110 | 1448 | ~2.17 s |
| **check removed entirely** | 0 | 0 | **22** | **669** | **0.70 s** |
| C reference (`-ffast-math`) | — | — | 7 | 648 | ~1.26 s |

Deferring the *branch* (keeping the `fcmp`) recovered ~3 %. Removing the
*compare* recovered 3.2x and took Briev **below the C reference**. So the cost is
the observation itself: `fcmp oeq %den, 0.0` consumes the divisor, and LLVM will
not fold `dsq / (0.5*dsq)` while that value is still wanted for a comparison.

## 4. Options, with the trade-off each one actually makes

| option | what changes | win | cost / risk |
|---|---|---|---|
| **A. IEEE floats** | interpreter stops raising for floats (`intrinsics.rs:1250,1257`); SPEC says float `/0` is `±inf`/`NaN`; native emits bare `fdiv` | **3.2x**, the fast era returns; parity with C's semantics improves | a program that divides by zero now propagates NaN instead of dying — the exact bug `b378ddf68` fixed. Silent-NaN detection must become a *declared* check (`IsNaN#`) or a diagnostic |
| **B. Declared choice** | keep the trap as the default; an author declaration (an ambiguity keyword, e.g. reuse `approx`, or a new `ieee` modifier) licenses bare `fdiv` for a callable | 3.2x where declared | two float semantics in one language; the declaration must be disclosed and documented, and the benchmark sources must write it |
| **C. Prove per site** | a proof consumer (§6b of the plan) | removes the check only where the prover discharges `den != 0` | **does not help `nbody_newton`**: `dsq` can be zero, so no proof exists. My earlier "needs a proof" conclusion generalised from this one case and was wrong as a strategy |
| **D. Hardware FP trap** | unmask the divide-by-zero exception; the CPU raises on the `divss` itself | no compare, no branch | x86/ARM-only (wasm has no FP traps), a library call can re-mask the flag, `SIGFPE` differs from `llvm.trap`, and unmasked FP exceptions interact badly with `-ffast-math` and with code that probes for inf |

Two facts that decide the choice, which are **the owner's call, not mine**:

- **Is the trap part of the language, or of the interpreter?** If the SPEC never
  said it, option A is a *correction* — the trap is an implementation detail
  that leaked into codegen and cost 3.2x. If it is intended, option B is the
  honest form: pay where you asked for it.
- **What protects against silent NaN** if the trap goes? Today the trap *is* the
  NaN detector for the division case. Option A should land with a replacement
  (a diagnostic when a NaN-producing division is provably reachable, or an
  `IsNaN#` check in the recipe), or it trades a slow benchmark for a silent
  wrong answer — a worse trade.

## 5. What this corrects in my own earlier work

- The "precise default" story (`2026-11-08`) is a *different* change and was not
  the cause here: with `approx` the codegen did not move, because `approx` never
  licensed the algebra this benchmark needs.
- The "needs a proof" conclusion was an over-generalisation from one program.
  The real cause is a **check with a semantics the language never wrote down**.
- The deferral work (§6a) was built and measured before this history was read.
  It was reverted correctly, but its premise was mis-framed: the question was
  never "how do we make the compare cheap", it was "**should this compare exist
  by default**".

## 6. Recommendation

1. Decide (owner): **is float `/0` an error in Briev, or IEEE?** The benchmarks
   say the interpreter's choice is expensive; the SPEC says nothing.
2. If IEEE: option A, with `IsNaN#`-based detection available and a
   `brieve`-level diagnostic recommended; re-run the suite and expect the fast
   era's numbers back (predicted from §3: nbody_newton at or below the C time).
3. If the trap stays: option B, disclosed per callable, and **write the float
   benchmarks' declaration** so the comparison against a `-ffast-math` C
   reference is symmetric. Option C remains the no-declaration path for code
   that can prove it.
4. In either case: **measure a correctness-motivated check like any other codegen
   change.** This one shipped with a rationale and no timing, and cost 3.2x on
   every float division in every program for a month.
