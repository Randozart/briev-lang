# RESEARCH: the `out` keyword — intended design, and what it does to #308

**Date:** 2026-12-18
**Mode:** RESEARCH (question from the operator: "What about the `out` keyword?
Investigate the intended language design so we can figure out what needs to be
done.")
**Pin used for experiments:** `briev-infer-exec` (briev-lang ≈ `da5361029`,
with #274/#275), `BRIEV_HOME=/home/randozart/briev-builds/briev-infer-exec/src`.

## TL;DR

1. **`out` is an observability pin, not an effect declaration.** By design it
   marks *call sites / variables / reactive firings as liveness roots*
   (survive DCE, block pure-loop folding). It is **not** a per-parameter
   "this parameter is written through" marker — `defn f(out p: T)` is a parse
   error, and pointer-mutation effects are **inferred** (#274), not declared.
2. **`out` is orthogonal to #308.** Experiments A/B: `out defn fill` and
   `out let b` do not change the observed symptom. And the symptom was never a
   write-loss bug to begin with — see #3.
3. **#308 is REFUTED — my probes used the bitcast lane.** The "garbage"
   `1.40129846e-90` is exactly `f32::from_bits(100)`. My probes wrote
   `(base as Data) as Float` / `dst[i] = base + i` — both route through the
   bit-preserving `Data` lane, not the numeric lane. With an explicit
   `as Float`, cross-defn `Ptr<Float>` writes **work** (Experiment D: "D OK").
4. **A new, real defect surfaced:** the *implicit* Int→Float coercion in
   `dst[i] = base + i` (Float element, Int RHS) lowers as a **bitcast**
   (trunc+bitcast = `f32::from_bits`), while the *explicit* `x as Float`
   lowers as a **numeric conversion**. The two paths are inconsistent.
   (To be filed as a new issue; #308 should be closed invalid/misdiagnosed.)

## The `out` keyword — intended design (what exists)

Source of truth: `docs/plans/2026-08-04-out-observability-and-native-stdlib.md`
("Core Design: Keywords are Pins, Never Accelerations"):

| Form | Mechanism | Semantics |
|---|---|---|
| `out defn` | call sites are liveness roots | call survives DCE; blocks pure-loop folding; body still fully optimized |
| `out node` / `out txn` | reactive firing pinned | the firing itself is kept |
| `out let` | the variable's reads/writes are liveness roots | never eliminated; does NOT force volatile (that's `vol let`) |

- `vol` **implies** `out`. `out` never forces volatile memory semantics.
- Propagation is **direct-only**: a pure fn calling an `out` fn is not
  transitively pinned (the `out` fn's own body is the root).
- Never-faster contract: a modifier that beats the default is a compiler bug.
- Implementation: `Token::Out` (`src/parser/helpers.rs:264` →
  `record_annotation`); prefix dispatch (`src/parser/definitions.rs:1723`
  "`out` → defn/node/txn/let"); consumer =
  `collect_observable_names` (`src/backend/mod.rs:935`) feeding DCE/folding
  gates; `transition_graph.rs:177` treats `out`/`vol` modifiers alike.
- Reserved-word guard: `'out' is a reserved keyword — it marks
  definitions/reads as observable boundaries — and cannot be used as an
  identifier` (verified live, Experiment E parse).
- SPEC anchor: `spec/SPEC.md:1187` — "`vol`/`mem`/`reg` apply to `let` only;
  `out` applies to a defn, node, txn, or let".

**Consequence:** there is no parameter-level effect declaration in the
language. Pointer/slice mutation is an **observable effect that the compiler
infers and attributes**: SPEC §14.2 (status note, 2026-12-18): "Pointer-root
effects propagate transitively through `defn` calls so the thread gate sees
which state array a callee writes; unknown roots are rejected for concurrent
workers." (`src/analysis/pointer_safety.rs`, #274) + affine region proofs
(`src/analysis/array_regions.rs`, #275).

## Experiments (all on the current pin, read-only, /tmp)

| Exp | Program shape | Result |
|---|---|---|
| A | `out defn fill(p: Ptr<Float>,…)` + `(base as Data) as Float` | still prints `1.4013e-90` — pin does not "fix" the symptom |
| B | `out let b` copy of the state field, same write | same |
| C | instrumented: callee and caller both print their address | **same address** (94575530876944) in callee and caller — pointer marshaling is correct |
| D | `p[0] = base as Float` (explicit numeric lane), cross-defn | **"D OK" — write IS visible; buf[0] == 100.0** |
| E | `defn fill(out p: Ptr<Float>)` | parse error: `out` reserved, prefix-only |
| F (p274d) | `&Float[256]` array-ref param, implicit `dst[i] = base + i` | values = `f32::from_bits(255)` etc. — **implicit coercion lowered as bitcast** |
| G (p274e) | same, explicit `(base + i) as Float` | `s0[255] = 255` ✓ numeric |

Decoding F: `s0[255] = 3.57331108e-92` = `f32::from_bits(255)`
(0x437F0000 reinterpreted as bits-255 = 0x000000FF → 3.5733e-92);
`s1[0]` = `from_bits(256)`; `s1[1]` = `from_bits(257)`; `s1[255]` =
`from_bits(511)`. All writes ARRIVE; the *value lane* is the bitcast lane.

## Why #308 is a misdiagnosis

- `docs/architecture/casting-protocol.md:45-54`: the `Data` lane is by design
  "through `Bits`/`Data` — `ptrtoint` / `bitcast` / `zext` / `trunc`, **no
  call** — identity on the word". `(s as Data) as Int` is the address; the
  lane is a reinterpretation, not a conversion.
- My #308 repro wrote `(base as Data) as Float` = `f32::from_bits(base)`, and
  asserted `buf[0] != 100.0` — the assertion is wrong *given the lane
  semantics the probe itself invoked*. The LLVM (`trunc i64→i32` +
  `bitcast i32→float`) is the documented Data-lane lowering.
- The "Ptr<Int> works / Ptr<Float> broken" contrast was real but explained:
  for `Ptr<Int>` the value round-trips bits-for-bits (Int IS the word), so the
  bitcast is invisible; for `Ptr<Float>` it is visible. Not a type-dependent
  bug.

## What still needs doing

1. **Close issue #308** (invalid / misdiagnosed) with the `from_bits`
   explanation + Experiment D as the positive evidence that #274's
   cross-defn pointer writes work for `Ptr<Float>`.
2. **File a NEW issue** (the real defect): *implicit Int→Float coercion in
   element assignment lowers as the bitcast Data lane, inconsistent with
   explicit `as Float` numeric lane.* Minimal repro = Experiment F vs G.
   Decision wanted from the compiler side: either (a) the implicit coercion
   takes the numeric lane, or (b) the implicit coercion is rejected by the
   typechecker (explicit cast required — "disclosed special treatment",
   consistent with the `#`-marker rule).
3. **Fix my untracked test** `briev-lang/tests/tier1/ptr_crossdefn_write.bv`
   — it encodes the bitcast probe and will fail forever; rewrite it with
   `as Float` (numeric) so it pins the POSITIVE behavior, or delete it.
4. **Unblock engine work** (b8mid / decoder dedup, GRIND task 3): cross-defn
   `Ptr<Float>` / `&Float[N]` writes are usable **today** with explicit
   `as Float` casts; #275 region proofs cover the parallel-worker case. No
   compiler prerequisite remains besides item 2 (and item 2 is avoidable via
   explicit casts).
5. **Optional docs line** (small, non-blocking): a one-line caution where
   the Data lane is documented — "`(n as Data) as Float` = `from_bits`, not
   numeric; use `n as Float`".

## `out` verdict

No `out` work is needed for the engine. It is an orthogonal observability
axis, fully designed and implemented per the 2026-08-04 plan. If the
operator ever wants a *declarative* per-parameter effect keyword
(`out p:` / `mut p:`) on top of the inferred effects, that is a **new
feature** (not specified anywhere; the reserved-word guard and parser
currently reject it) — flag it as a discussion item, not a bug. Under the
"keywords are pins" philosophy it would be an explicitness pin, but the
inference machinery (#274) already covers the stated needs.
