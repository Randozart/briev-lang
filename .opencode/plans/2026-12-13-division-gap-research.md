# The gap is division algebra, not state traffic

**Date:** 2026-12-13
**Mode:** RESEARCH. No code changed; two `.md` files.
**Correction level:** this note **rerfutes** two levers in
`.opencode/plans/2026-12-13-loop-state-traffic.md` (L1 state-promotion and, in
part, the load-caching idea that preceded it). Read this first.

---

## 1. The owner was right: state promotion was already fixed

| artefact | what it establishes |
|---|---|
| `docs/architecture/minimal-state-and-purity.md` (2026-07-31) | the design: classify every state field as loop-invariant / loop-carried / boundary-only / dead, so the hot loop has **zero `%State` traffic** (§1, §3, §6.2) |
| `src/analysis/loop_carried.rs::classify_fields` (l. 37) | the classifier exists, with the four-class doc comment |
| `src/analysis/loop_shape.rs:271, 653-656` | it is computed into `LoopShape::field_classes` |
| `src/analysis/destination_model.rs:1009-1029` | **consumed**: `LoopCarried` → phi, `LoopInvariant` → hoist, `Dead` → drop |
| `loop_engine/counter.rs::emit_countable_main` (PerFieldPhi) | emits the phis the plan names |

And it works. `nbody_newton`'s loop body opens with phi registers, not memory:

```llvm
.cm_body:
  %t300 = fsub float %ppf269, %ppf270     ; carried fields ARE phis
```

(The older `docs/2026-06-04-deep-dive-briev-slower.md` describes the world
*before* this — "one `load %State` per tick, `extractvalue` per field" — and its
recommendation to "accept 1.05x" for kalman is superseded by the July design.)

### What I got wrong, and why

My earlier count of "157 loads + 77 stores per iteration" was taken over the
whole of `@main`, which includes the **epilogue and the print tail**. The three
`%state`-taking calls (`print_float`, `put_char`, `stdout_flush`) sit *after*
`.cm_end_266` — they cost nothing per iteration. The loop body itself is clean.
Lesson repeated from this repo's own methodology: count the region you claim,
not the function that contains it.

## 2. The corrected loop-body census (`nbody_newton`, `.cm_body` → `.cm_latch`)

| quantity | count | note |
|---|---|---|
| instructions | 1562 | |
| `load` | 110 | **module globals** (`load float, ptr @dt`), not `%state` |
| `store` | 32 | |
| `getelementptr` | 32 | |
| **`fdiv`** | **120** | |
| **division guards** (`fcmp oeq` + `br` + trap block) | **120** | one per division |

## 3. The realized difference: 118 divisions vs 7

| binary | `divss`/`divsd` in `main` | float arith in `main` |
|---|---|---|
| Briev (`benchmarks/nbody_newton`) | **118** | 453 |
| C (`benchmarks/nbody_newton_c`, built `-ffast-math`) | **7** | 84 |

The benchmark's Newton iteration computes `dist = dsq * 0.5` then `dsq / dist`.
Under IEEE that is not simplifiable — but with `-ffast-math` C's optimiser
collapses it (`X / (0.5 * X)` ⇒ 2.0), which deletes most of the iteration's
divisions *and* their guards. **That is the 2.04x.** The instruction-count ratio
(1469/648 = 2.27) is dominated by this one algebraic fact.

## 4. Why the `approx` licence I landed changes nothing here

`53fdab489` emits `reassoc contract` for a callable declared `approx`. Folding
`X / (0.5 * X)` needs the optimiser's permission to *reassociate through a
division* and to use a **reciprocal** — i.e. `arcp` (and `reassoc`), which I do
not emit. `contract` licenses FMA fusion only. LLVM's fast-math flag set is
`reassoc`, `nnan`, `ninf`, `nsz`, `arcp`, `contract`, `afn`, `fast`
(LLVM LangRef, fast-math flags: <https://llvm.org/docs/LangRef.html#fast-math-flags>).
So the measured "no change with `approx`" is explained by the flag I omitted,
not by the licence being useless.

This is a **SPEC decision**, not a codegen tweak: `arcp` changes results (a
reciprocal is not exactly rounded), and §2.4 currently ties `approx` to
*reassociation of folds*. Widening its meaning needs the owner and a SPEC edit;
the honest alternative is a separate, explicitly-named licence.

## 5. The guards are a second cost and an optimisation barrier

`src/backend/llvm/emit_expr.rs:1135-1160` (HIR path; the AST arm mirrors it at
~2182) emits, for **every** float division:

```llvm
%cmp = fcmp oeq float %den, 0.0
br i1 %cmp, label %divzero, label %divcont
divzero: call void @llvm.trap()  br label %divcont
divcont:
```

Two costs, one site:

1. **Instructions**: 240 of 1562 (15 %) — 120 compares, 120 conditional branches.
2. **Structure**: each guard splits basic blocks in the middle of the arithmetic,
   so SLP vectorisation and FMA fusion cannot cross it. This is why the
   `approx` experiment produced *identical* codegen: the licence was fine, the
   blocks were opaque.

Nothing consumes a proof here. Briev already has the facts to elide most of
these (the program's own `dsq > 0` guard), which is precisely the AGENTS Rule 25
obligation: *a discharged obligation is an optimisation input; keep the source
guard, elide the runtime check*.

## 6. How comparable systems handle the same trade-off

- **C/Clang, Rust, Go (integer division)**: no branch at all — they rely on the
  hardware fault. Not available for float: IEEE defines `x/0.0` as ±inf/NaN, so
  a trap must be *explicit*.
- **Clang float division**: unguarded; division by zero is simply not UB and
  not trapped. Briev's trap is a deliberate interpreter-parity guarantee
  (SPEC: native codegen must match `RuntimeError::DivisionByZero`), so it cannot
  be dropped wholesale.
- **The standard escape when a check must exist but is provable**:
  (a) hoist **one** check for a group and keep it outside the loop;
  (b) feed the fact to the optimiser as `llvm.assume` / `nofpclass(zero)`
  (LangRef: `nofpclass` "no zero inputs"), so redundant checks and hoisting
  follow;
  (c) keep the trap block `cold` (already effectively cold via `llvm.trap`).
  Briev has the prover that (b) presupposes — which is why Rule 25 names this
  exact shape.
- **Fast-math as a language licence**: Rust has no stable fast-math; C exposes
  `-ffast-math` globally; Julia uses `@fastmath` per expression. Briev's
  `approx`/`exact` pair is closest to Julia's `@fastmath` but scoped to a
  callable — a defensible design, *provided the flag set actually matches the
  declared intent*.

## 7. The experiment that settles it (2x2, one hour)

Hand-edit the emitted `.ll` (never the source), link with the harness command
(`clang -O3 -flto -march=native -ffast-math -fdata-sections -ffunction-sections`),
time interleaved at one `BOUND`, 5 runs, output checked first:

| variant | guards | flags | what it proves |
|---|---|---|---|
| A | present | today (`reassoc contract`) | baseline |
| B | removed | today | cost of the guards alone (predict ~15 %) |
| C | present | `+ arcp nsz` | licence alone, blocked by guard blocks (predict ~0) |
| D | removed | `+ arcp nsz` | **the C-equivalent** — the ceiling |

Decision rules, written before measuring:
- If **D** does not approach 1.0x, the algebraic story is wrong and I stop
  claiming it.
- If **C ≈ A** while **D ≪ B**, that confirms the guard is an optimisation
  barrier, not merely 240 instructions — and the order of work is fixed
  (guards first, licence second).
- If **B ≈ A**, the guards are cheap and only the algebra matters.

## 8. Revised work order

1. **S0** — run the 2x2. Nothing is implemented before it.
2. **S1** — proof-consumed guard elision (Rule 25): the division emitter asks
   the prover for `den != 0`; unproven divisions keep their guard. Gate with two
   arms (proven ⇒ no guard; unproven ⇒ guard), plus a positive floor.
3. **S2** — decide the `approx` flag set with the owner (SPEC §2.4 edit):
   `reassoc contract` today; `arcp nsz` would license the algebra C gets. Gate:
   a fixture declaring `approx` emits the full agreed set, `exact` emits none.
4. **S3** — re-run the benchmark suite; record in `benchmarks/RUNS.md`.

## 9. What is *not* wrong

The minimal-state design, the phi emission, and `approx`'s consumer all work as
designed. The gap is that Briev's *precise* semantics are doing more arithmetic
than C's `-ffast-math`, plus a guard per division that both costs instructions
and blocks the optimiser. That is a semantics-and-licence question, which is why
it survived a "just optimise it" framing for so long.
