# Keyword Taxonomy and Ambiguity Keywords — discussion capture

**2026-09-30.** Status: **discussion record — decisions pending.** This
captures a design discussion; it does not yet amend the Golden Rules. It
exists so the decisions are made deliberately, not by drift.

> **Update (2026-09-30, later):** the open questions below were decided in
> `gpu-syntax-decision-record.md` (§6 D1–D27). Read that for the resolved
> syntax; this document remains as the reasoning record of the three
> categories and the resolution rule.

**Companions:** `proof-vs-shape.md` (eternal vs temporal),
`derivation-not-recognition.md` (the compiler's obligation),
`briev-capability-frontier.md` (expressiveness closure),
`briev-vs-cuda-thesis.md` (why proof beats UB), `abv-gpu-doctrine.md`
(one plan, per-vendor projections),
`docs/plans/2026-09-30-hardware-manipulation-expressiveness.md`
(reach every hardware capability — the manipulation surface).
**Feeds:** Golden Rules 2, 3, 22.

---

## 0. Why this document exists

We were designing a GPU "cooperative execution" surface and kept circling
one question: *what may a keyword ever do, and what must the compiler
derive on its own?* The discussion produced (a) a distinction that had been
collapsed, and (b) a resolution rule. Both are recorded here, unresolved.

## 1. The premise: declare intent, derive everything determinate

Briev's compiler reads the whole program — the reactive node DAG, the
contracts, the proofs (disjointness, single-writer, lifetimes,
associativity), the iteration structure, the layout intent. From that it
must derive the execution. The obligation:

> **Every determinate choice is the compiler's to make, and the compiler's
> default must be the fastest code for the declared semantics.** A keyword
> is legitimate only where something is *not* determinate.

The machine form of "not determinate" is **ambiguity**.

## 2. Three distinct categories (do not conflate)

Earlier in the discussion two different things were folded together. They
are separate:

### 2.1 Strategy keywords
`seq`, `vol`, `pack`, `async`, `sync<group>`, `atomic`, `union`, `trap`
(the existing Rule 2 set).

- Express **intended behaviour** the plain efficient codegen would
  otherwise choose differently.
- **May never lead to faster code.** The fastest code for the *same
  semantics* must already be the default; a strategy keyword only
  **constrains** (correctness/intent). "Requiring a keyword to win is a
  failing default."
- They say: *"do it this way (even if slower) because the default would be
  semantically wrong."*

### 2.2 Ambiguity keywords
The category this discussion named. Canonical example: **memory —
`store` or `free`.**

- **Declared at the site of confusion.**
- Used when a **strategy must be chosen** and the **effectiveness of either
  strategy is uncertain and up to intent**.
- They say: *"this is what I meant"* — where the compiler has no
  determinate basis to pick.
- Because the compiler *cannot rank* the strategies, there is no
  "fastest default" to leak; any speed difference is a consequence of the
  author's declared intent.

### 2.3 Intrinsics / fundamentals
Hardware primitives the compiler knows (`Sqrt#`, `Mmap#`,
`SubgroupFAdd#`, …; the target's instruction set). A **separate category**
from both keyword kinds: they name machinery, not behaviour or ambiguity.
Author-facing access to one is legitimate only for a *required hardware
semantics* or as a *retirement-gated derivation gap* — never as a speed
lever.

## 3. The discriminator

| | Strategy keyword | Ambiguity keyword |
|---|---|---|
| Trigger | default codegen would violate intended **behaviour** | compiler must **choose a strategy** it cannot rank |
| Nature | a **constraint** | a **selection** |
| Speed | **never** faster (default already fastest for the semantics) | may differ; no determinate default exists |
| Placement | rides the declaration/modifier | **declared at the site of confusion** |
| Disclosure | explicit, by the author | compiler **warns its default pick**; **errors** when it truly needs the decision |

## 4. The observability razor (from the discussion)

> A keyword is legitimate **iff removing it changes observable
> behaviour**. Speed is never the argument — it is at most a consequence.

Corollaries:
- A keyword whose removal preserves all observable behaviour is a
  **performance hint in disguise** → fix the default; never keyword it.
- A keyword for a choice the contracts already determine is **redundant**
  (the compiler derives it) → bug.

The razor is stated in *observable behaviour*, not performance, so it
survives the "semantic difference happens to be faster" case.

## 5. Ambiguity resolution rule (the warn/error arm)

> **The compiler never resolves an ambiguity silently.**
> - **Benign** (a defensible default exists): it **picks the default and
>   warns**, disclosing the pick and the keyword that would override it.
> - **Material** (no defensible default / the wrong pick is unsound): it
>   **errors**, demanding the decision.

Severity criterion — **soundness**, not taste:
- **Error** iff the compiler cannot pick a behaviour consistent with the
  declared contracts (any choice is arbitrary, or the wrong choice is
  unsound: a race, a use-after-free, an observing reorder). The program is
  under-specified.
- **Warn** iff a defensible default exists but intent may differ.

This merges, without contradiction: Rule 2 (the default), Rule 3 (the
warning discloses it), Rule 22 (the error arm — unclassified eligible
pairs are a hard error).

Illustrative placements (to be decided):

| Ambiguity | Default pick | Arm |
|---|---|---|
| Simultaneity (`async`/`sync<group>`) | none defensible | **error** (Rule 22) |
| Memory ownership (`store`/`free`) | free at scope end | **warn** if sound; **error** if a free would be unsound |
| Volatility (`vol`) | non-volatile | **warn** if the address looks MMIO/IO |
| Atomicity (`atomic`) | non-atomic | **error** if overlapping writes can't be proven safe |

### 5.1 The memory-ownership error arm, as landed (2026-12-09, W2)

The table above is doctrine; this is what the compiler actually does.

- **Default:** the lifetime scheduler derives ownership. Every field whose last
  consumer has run is freed automatically; the author writes nothing.
- **Hints disclose an exception:** `free x;` declares this use is the last one;
  `keep x;` declares the scheduler must not free it (it escapes or is freed
  elsewhere).
- **Warn arm:** a `keep` on a field the scheduler would not free anyway is
  redundant — it is disclosed, not obeyed silently.
- **Error arm:** an explicit `free`/`keep` on a **non-foldable** last consumer is
  unsound. "Non-foldable" is the operative word: the scheduler proves it cannot
  honour the hint, so the hint is a lie about the program, not a preference. The
  program does not compile; the diagnostic names the field and the reason.
- **Silent fallback is the third arm and it is deliberate:** a field that simply
  lives for the whole program (never freed) is *not* an error. Nothing was
  declared, so nothing is contradicted — the scheduler picks "lives for the
  program" and says nothing. Only a contradicted hint errors.

Implementation: `src/analysis/global_lifetime.rs` (AST) and
`src/hir/global_lifetime.rs` (HIR) both return `free_errors`; the backend lifts
them to compile errors, so the two lanes cannot disagree. Tests:
`unsound_free_is_an_error`, `unsound_keep_is_an_error`,
`sound_free_is_not_an_error`.

### 5.2 The escape hatch cannot contradict a derived fact (2026-12-10, W3′)

The release side has a second arm, and it is the more important one: it does not
depend on the author declaring anything.

- **The derived fact**: the allocation analysis proves which values escape — the
  DAG records `Return` and `StateWrite` sinks (`src/analysis/allocation.rs`).
- **The hatch**: `Free#` is the disclosed escape from the ownership scheduler.
- **The rule**: where the hatch contradicts the derived fact, the program is
  rejected. `Free#` of a returned or state-stored allocation hands the receiver
  a pointer into freed memory; it is not a preference, it is a use-after-free.

Three calibration lessons are baked into the implementation, and each is a class
of false positive that a naive rule produces:

1. **A callee that returns its argument is not retaining it.** `summarize_escapes`
   marks a position `true` when the callee's RESULT may alias the argument, which
   is a different claim. Retention therefore has its own proof-based summary
   (`summarize_retains`): a parameter is retained only when the body proves it
   reaches program state (directly or through another proven-retaining callee).
   An unknown or foreign callee proves nothing and marks nothing — the polarity a
   veto needs, since it must never reject on ignorance.
2. **A call result does not denote its argument.** `int_to_str` correctly frees a
   scratch buffer after `briev_bits_to_str` has copied out of it.
3. **Branches are not paths.** `tty_snapshot` frees on the error path and returns
   the buffer on the success path; pairing those is an artefact of a flow-
   insensitive graph.

Hence the check is deliberately LOCAL: the free and the escape must occur in the
same statement list, and a free only ever compares against escapes inside its own
list. It found 11 real sites in `lib/std` on its first run — every one of them
`Free#` of the String header the function was about to return. Plan:
`.opencode/plans/2026-12-10-w3-escape-hatch-veto.md`; tests:
`tests/escape_free_ownership.rs`.

### 5.3 Inspecting reclamation decisions

Run `brievc build program.bv --explain=reclaim` to see which analyzed
callables qualify for a local reclamation region and why a proof was refused
when the analysis recorded a reason. The report goes to stderr. It describes
the frontend plan. Region emission still depends on the target, and a
per-iteration region requires an emitted tail loop.

### 5.4 Foreign ownership annotations (`borrow` / `consume`, 2026-12-17)

The first implemented ownership vocabulary is the `frgn` parameter prefix:

```briev
frgn view(borrow input: Ptr<Byte>) -> Int from #Link<view>;
frgn take(consume arena: Arena) from #Link<arena>;
```

`borrow` promises the foreign callee does not retain the argument, so
process-global initializer storage reaching it remains Briev-owned and is
reclaimed at a managed exit. `consume` transfers ownership away from Briev and
excludes that storage from reclamation. An unannotated object-pointer parameter
reached by process-global initializer storage is a hard error at the call site:
the compiler asks for one of those two declarations instead of guessing. The
remaining ownership categories (`owned`, `shared`, `borrowed<source>`) are not
implemented yet. Details live in `spec/SPEC.md` §14.1.

## 6. What this implies for the compiler

- **Everything determinate is derivable.** The only non-derivable thing is
  **ambiguity resolution** — so the set of legitimate keywords is exactly
  the set of observable ambiguities we admit.
- The compiler owes a **general ambiguity analysis**: per class, it
  produces a default pick, a warning, or an error. Existing detectors
  (concurrency gate, volatility ranges, liveness) become class producers.
- "Draw the DAG" answers the cooperation question: parallelism, tiling,
  staging, fusion, reduction trees, barrier placement, memory placement,
  instruction binding are all **derivable** from the DAG + proofs +
  `atomic`/`sync`. There is no need for new GPU scope/shape keywords; a
  missing derivation is a **derivation backlog**, not an expressiveness
  gap.

## 7. Open questions (decisions pending)

1. **Discriminator**: is it confirmed that strategy = behaviour constraint
   (never faster; default fastest) and ambiguity = strategy selection the
   compiler cannot rank, declared at the site, up to intent?
2. **`async`/`sync<group>`/`atomic`**: strategy keywords (required
   concurrency/atomicity behaviour) or ambiguity keywords (concurrency
   strategy selection)? Rule 2 currently lists them as strategy keywords.
3. **Placement**: is "declared at the site of confusion" *definitive* of
   ambiguity keywords, versus strategy keywords riding declarations?
4. **Warn/error scope**: does the warn-the-default / error-when-needed rule
   apply **only** to ambiguity keywords, with strategy keywords simply
   being explicit constraints?
5. **Ambiguity classes**: memory (`store`/`free`) canonical — what others
   (schedule choice, layout choice, accumulator/precision choice)?
6. **Intrinsics/fundamentals as a third category** — confirmed separate?
7. **Documentation home**: this doc, or a section in
   `derivation-not-recognition.md`?

## 8. Non-decisions (explicitly *not* adopted)

- No new GPU scope/shape/strategy keywords. Cooperation is to be derived;
  `atomic`/`sync<group>` cover the ambiguous cases.
- The earlier provisional "ambiguity keyword taxonomy" (which listed
  `seq`/`vol`/… as ambiguity keywords) is **withdrawn** — those are
  strategy keywords.
- A keyword that is faster only because the default was deficient is a
  **bug**, not a feature.

## Numeric ambiguity pair: `approx` / `exact` (2026-11-08, P1)

- **Category:** ambiguity keywords (declared at the site of confusion; never
  speed keywords).
- **Problem:** float add/mul are not associative — reassociating a reduction
  changes rounding vs source-order evaluation. The default is precise.
- **`approx`** (node/txn prefix, and per-fold `approx foreach`): the numeric
  result may deviate within FP rounding; licenses float fold reassociation
  (parallel reduction lane).
  Planned stdlib compression: `approx discards the precise right of this node`;
  consumed by the fold lane, disclosed in diagnostics.
- **`exact`** (node/txn prefix, and per-fold `exact foreach`): asserts the
  precise sequential result is required; suppresses the parallel fold lane;
  pins no contraction. A per-fold declaration overrides the node-level pair;
  `seq` outranks both. An
  assertion, not a requirement (the default is already precise). `exact` +
  *proven* exactness may still use the parallel lane when the derivation tier
  lands (result identical).
- **Both:** contradiction error.
- **Not:** a speed keyword, a contract weakening, or a global `-ffast-math`
  policy. `!>` numeric keys are not the author surface (retirement pending).

## The `seq` contract (2026-11-08)

`seq` asserts the declared order is part of the observable semantics:

- **Declarations:** `seq struct` = declaration-order layout; `seq let`
  array = sequential/predictable layout, compiler layout optimizations
  (16B alignment, vec4/pair retypes) disabled. Layout is observable across
  FFI/raw-storage boundaries.
- **Loops:** `seq foreach` = iteration order is observable — no reordering,
  overlap, or parallelization that changes the order of effects (FFI calls,
  overlapping writes, ordered accumulation, `break`).

No reordering/vectorization is a **consequence**, not the purpose. If the
order is provably unobservable, the declaration is redundant (razor) and is
diagnosed when the proof is available. `seq` never makes code faster;
requiring it to win is a failing default.

Relationship to the numeric pair: `exact` = the numeric result must match
precise source-order evaluation; `approx` = rounding may differ; `seq` = the
effect/iteration order is observable (which also pins float accumulation
order, so a `seq` float fold is not reassociated). `seq` + `approx` can
coexist: order pinned across iterations, per-op contraction still permitted.

## `parallel` iteration (2026-12-17)

`parallel item in items { ... }` is a standalone iteration keyword, sibling of
`foreach` — not a prefix modifier. It asserts that iteration order is not
observable, licensing LLVM reordering/vectorization and, for a float fold in
its body, `approx` reassociation.

The compiler gates the memory-parallel licence on its write-surface proof:
state-array writes must be disjoint over the loop domain, reads of written
arrays must use the same index, and calls must be read-only. Proven maps get
`llvm.loop.parallel_accesses` plus one `!llvm.access.group` on state/global
accesses; non-proven loops keep only the numeric/vectorization licence. A
carried scalar accumulator is therefore never marked memory-parallel.
`seq foreach` emits `llvm.loop.vectorize.enable = false`; plain `foreach`
stays metadata-free and precise.

## Affinity ambiguity: `on thread <N>` (2026-11-15, Stage 1 landed)

- **Category:** ambiguity keyword, declared at the site of confusion (on the
  node/txn), never a speed keyword.
- **Problem:** the compiler cannot rank cores. Cache locality, NUMA distance
  and real-time isolation are properties of the *deployment*, not the program,
  so beyond "let the reactor decide" there is no defensible default to leak.
- **Surface:** `on thread <N>` pins the node to reactor worker `N`;
  `on thread any` states the default explicitly. Absent = the default, and the
  default stays one efficient worker. `on`/`thread` are contextual identifiers,
  never reserved words. The pin is orthogonal to `async`/`sync<group>`:
  affinity answers WHERE a node fires, concurrency classification answers
  WHETHER two nodes may fire together (Rule 22 keeps that authority).
- **What the compiler owes:** the workers run truly concurrently, so a pinned
  program must prove cross-worker independence — jointly satisfiable guards and
  no write/write or write/read overlap between different workers — and each
  such pair must be `async` on both. Array accesses are compared at affine
  region granularity `(root, base, stride, extent)` when proven; an unproven or
  non-affine index keeps the conservative whole-root check. Anything less is a
  data race, and a race is refused, not tolerated. Plan:
  `docs/plans/2026-11-15-thread-assignment.md`.
- **Not:** a speed keyword (a keyword-beaten default is still a failing
  default), a queue mechanism (`queue` stays a stdlib ring + `sync<group>`),
  or a licence to skip `async`.

## `wait` (2026-12-10, W6 — core keyword, not an ambiguity)

- **Category:** a third kind — a *sequencing* requirement (a timing gate), not a
  strategy keyword and not an ambiguity keyword. It states that execution may not
  proceed until a condition holds.
- **Why a keyword rather than a library call:** "do not go past this until E" is
  a control-flow fact the scheduler must honour. A library call could be
  optimised around; the statement is the intent.
- **Not `when`:** `when c { b }` is a one-shot guard (run `b` once if `c`), and a
  false guard simply skips. `wait c;` is temporal: the *following* statement
  waits. Collapsing the two would hide which one the author meant.
- **Not `check`:** `check c;` is a static assertion with no runtime meaning;
  `wait` is purely runtime sequencing.
- **Not a speed keyword.** It never buys performance and must never be required
  to reach it (Rule 2).
- **What the compiler owes today:** evaluate the condition (so its observable
  reads are emitted and ordered) and disclose that it does not yet spin — a true
  spin-until-true needs basic-block splitting. SPEC §11.7 states the lowering
  honestly rather than implying a block.

## `device` (2026-12-09, W1 — declared register file, not a keyword conflict)

- **Category:** a declaration, like `data`/`trg`. `device` is contextual: it is
  recognised at top level before an identifier, so programs that use `device` as
  a name elsewhere are unaffected.
- **Why it exists:** `VolatileStore#(addr, value)` made the author restate the
  address, the width and the access intent at every site, and nothing checked
  that the register was writable. A `device` block declares the layout and the
  per-field capability once, and each access is a volatile load/store at a
  derived offset.
- **Disclosure:** the field name says which register; the declaration says
  whether it may be written (`rw`/`ro`/`wo`). Writing a `ro` field is a compile
  error, which is the whole point — the capability is not a comment.
- **Relationship to `@` pins:** an addressed trigger (§13.1) is an input pin;
  `device` covers output and mixed registers. Both are volatile; both make the
  memory location the observable.
