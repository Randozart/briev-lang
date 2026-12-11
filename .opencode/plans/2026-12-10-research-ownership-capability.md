# Research — ownership classification, and what to do with the allocation-lifting pass

**Date:** 2026-12-10
**Status:** research + recommendation. No code changed.
**Scope:** the two items left open after W3′ — (1) `src/hir/owned_storage.rs`
matches Briev type **names** (`is_string`/`is_list`), against Golden Rule 19; (2)
the allocation-lifting pass in `2026-12-09-hardware-closure-and-allocation.md`
§3 W3, still specified-but-unbuilt.

---

## Method

Repo: exhaustive grep for name-based type inspection, then read the surrounding
decision logic; read the universe's metadata machinery; enumerated the gates that
would catch a mistake. External: MLIR interface documentation, Rust's
`needs_drop`, and LLVM's standard pass list.

---

## Part A — the ownership-classification gap

### A1. The symptom is bigger than one pass, but smaller than the grep suggests

A repo-wide search for `Type::Custom(n) if n == …` / `Type::Generic|Applied(n,_) if n == …`
returns ~28 sites. They are **not one problem**; they answer four different
questions:

| Question | Sites (examples) | Verdict |
|---|---|---|
| **Does this type own heap storage?** | `hir/owned_storage.rs:506,510,514`; `analysis/defn_liveness.rs:924`; `analysis/enum_repr.rs:245`; `hir/enum_repr.rs:389` | **the real defect** |
| What is this scalar's representation? | `analysis/storage_class.rs:246`; `hir/storage_class.rs:126`; `backend/llvm/emit_expr.rs:7547-7548`; `plugin/composite.rs:396-399` | different mechanism; scalar repr is legitimately fixed |
| Is this the receiver/`Self`/`Ptr`? | `typechecker/mod.rs:10261`; `backend/llvm/mod.rs:9334`; `backend/llvm/mod.rs:9584` | structural, not type knowledge |
| Plugin/compile-time surface (`Expr`, `ExprItem`) | `plugin/composite.rs:53`; `analysis/variadic_specialize.rs:64` | metaprogramming surface |

So the honest framing: **the compiler has no type-capability layer**, and the
ownership question is the one that actually hurts. Scalar-representation checks
are not the same bug and must not be swept into the same migration.

### A2. Three independent implementations of "owns heap storage"

- `hir/owned_storage.rs`: `is_string` (`:506`), `is_list` (`:510`),
  `owned_ty = is_string || is_list` (`:514`), consumed at **15+ decision points**
  — `:493,500,503,524,551,1007,1058,1641,1723,1772,1806,2064,2307,2431,2750`.
- `analysis/enum_repr.rs:245` + `hir/enum_repr.rs:389`: `heap_owned_initializer`,
  a separate shape-based derivation for enum payloads.
- `analysis/defn_liveness.rs:924`: its own `Type::Custom(n) if n == "String"`.

Three implementations, one question, all by name. That — not the two functions in
`owned_storage` — is the defect.

**A counter-example already in the tree, and it is the right pattern:**
`backend/llvm/mod.rs:10496` `is_heap_coll(&self, base: &str)` looks like name
matching but is not — it consults `self.ctx.coll_storage.get(base)`, a table of
*derived storage facts* populated from declarations. The backend already asks a
fact table; the HIR pass asks a name.

### A3. The mechanism exists; nothing uses it for this question

- `ResolvedType` carries `properties: HashMap<String, PropertyValue>`
  (`src/type_universe/mod.rs:73`), populated from `spec` metadata at
  `mod.rs:489-507` (`Int`/`String`/`Bool` values).
- `String` is seeded with properties — `Cast.String`, `alignment` — at
  `mod.rs:529-560`. There is **no ownership property**.
- **`List` is not a universe entry at all** (`grep '"List"' src/type_universe/`
  finds nothing), and `resolve_type` returns `None` for `Type::Generic|Applied`
  (`src/type_universe/resolve.rs:14-56`, `_ => None`). Any capability query must
  therefore handle applied types explicitly, or `List` must become a universe
  entry. This is the main mechanical wrinkle of the whole idea.

### A4. Rule 19's letter vs spirit

Rule 19's stated mechanical check scopes to `src/backend/llvm/` and `src/glue/`.
`owned_storage` is `src/hir/`, so no gate is currently red for it. Fixing it is
*doctrine* work, not a red gate — which affects how it should be scheduled.

### A5. The gates that would catch a mistake

`owned_ty` decides **release insertion** (`ReleaseOwned`/`TempTransfer`),
**tail-loop ownership**, and **static-return summaries** — so changing its answers
moves emitted IR. Available coverage:

| Gate | What it pins |
|---|---|
| `tests/ir_skeleton.rs:178` `HIGH_RISK_FIXTURES` (19 `.ir.skeleton` pins) | exact emitted IR shape per fixture |
| `tests/daily_use_smoke.rs` tier1 corpus | stdout of 152 programs against `.golden` |
| `tests/memory_campaign.rs` (ASan) | no leak / no UAF on the memory families |
| `tests/reclamation_runtime.rs`, `hir_reclamation_parity.rs`, `publish_reclamation.rs` | release behaviour |
| `src/hir/owned_storage.rs:3526` `#[cfg(test)]` (194 `fn` in the file) | unit-level behaviour |

That is unusually good coverage for an IR-sensitive refactor — and it yields a
sharp acceptance criterion (see A6).

### A6. The acceptance criterion that makes this safe

On every program in the repo, the capability predicate should return **exactly
what the name checks return today** (`String` and `List` are the only owned types
in practice). Therefore: **all 19 `.ir.skeleton` pins must be byte-identical, and
every tier1 golden must be unchanged.** If a pin moves, the refactor changed
meaning — which is precisely the failure mode to fear. Zero drift is the test, not
a hope.

---

## Part B — external practice (what comparable systems do)

### B1. MLIR: type interfaces, not type names

> "The goal is to be able to express transformations/analyses in terms of these
> interfaces without encoding specific knowledge about the exact operation or
> dialect involved. This makes the compiler more easily extensible by allowing
> the addition of new dialects and operations in a decoupled way with respect to
> the implementation of transformations/analyses."
> — <https://mlir.llvm.org/docs/Interfaces/>

Three details are directly applicable:

1. **Capabilities are attached per type and queried generically.** A pass asks
   "does this type implement X?" — never "is this type named Y?".
2. **External models** let you attach a capability to a type whose definition you
   do not own, and `declarePromisedInterface` turns a *missing registration* into
   a load-time error rather than a silently wrong answer.
3. MLIR explicitly warns that two diverging implementations of one interface are
   a bug class — exactly what A2 found here.

### B2. Rust: a capability query with a specified direction of conservatism

`std::mem::needs_drop<T>()` is a *generic capability query* derived from the
`Drop` trait, not from a type name:

> "This is purely an optimization hint, and may be implemented conservatively: it
> may return true for types that don't actually need to be dropped… However if
> this function actually returns false, then you can be certain dropping T has no
> side effect."
> — <https://doc.rust-lang.org/std/mem/fn.needs_drop.html>

The lesson is the *polarity discipline*: a capability query must state which
direction may over-approximate. For ownership, over-approximating "owns storage"
costs a redundant release path; under-approximating leaks. The predicate must say
which way it errs. (This is the same discipline that made `summarize_retains`
work: "no proof" must mean "no error" for a veto, and "no proof" must mean "may
own" for a release.)

### B3. LLVM: aggregate-promotion by shape belongs to the optimiser, on IR

From the standard pass list (<https://llvm.org/docs/Passes.html>):

- `sroa` — "breaks up alloca instructions of aggregate type… into individual
  alloca instructions for each member if possible. Then, if possible, it
  transforms the individual alloca instructions into nice clean scalar SSA form."
- `mem2reg` — "promotes memory references to be register references. It promotes
  alloca instructions which only have loads and stores as uses."
- `argpromotion` — promotes by-reference parameters to by-value "if it can prove,
  through the use of alias analysis, that an argument is only loaded".

These are exactly the transformation the allocation-lifting pass proposed, and
LLVM performs them **on IR, licensed by alias/escape proofs**, after we emit.
That is the decisive external fact for Part C.

---

## Part C — the allocation-lifting pass

### C1. The licensing fact is already consumed

`analyze_alloc_strategies` assigns `Arena | Alloca | Inline` precisely *because*
a value does not escape (`src/analysis/allocation.rs`, `compute_reaching_allocs`).
A non-escaping `Alloc#(n)` + `Store#` loop therefore already gets the efficient
treatment. A "typed declaration" adds nothing on the allocation axis.

On the layout axis, the only thing it could add is a representation — `String`'s
`[len][bytes][NUL]`, which codegen already owns (`helpers.rs:1015,1100`) and for
which stdlib now has exactly one adoption primitive (`cast_lanes::cstr_to_string`,
landed today), or a homogeneous buffer, which is just a `List`/array construction.

### C2. It would duplicate `sroa`/`mem2reg` in the frontend

Per B3. And Rule 23 forbids pattern-matching a shape; a *proof-licensed* rewrite
would be legal, but the proofs (aliasing/escape) are what LLVM already has, on the
form it already canonicalises.

### C3. The empirical question, and how to settle it cheaply

Does any non-escaping `Alloc#`+`Store#` site exist that is **not** already
`Alloca`/`Inline`/`Arena`? If the set is empty, the pass has no inputs and should
be retired in writing rather than built. Measurement sketch (≤1 hour, no product
change): parse the corpus, find `Alloc#` calls whose strategy from
`analyze_alloc_strategies` is `Malloc`, and among those count the ones whose
result is never returned/state-written. Expected: 0–2.

---

## Recommendation

### Item 1 — the capability already exists; lift it, do not invent one

**Correction (owner's challenge, 2026-12-10): `coll` already is the declared
surface, and it already carries precise semantics.**

- SPEC §8.10 (`spec/SPEC.md:1711`): a `coll` is *"the native strategy keyword for
declaring collections… the author writes the storage shape (the one sequence
member) and the compiler owns the rest"* — including **compiler-owned Length
semantics** (length/capacity are hidden slots, never declared fields).
- `lib/std/collections.bv:99` declares `coll obj List<T> { inner: ListBuffer<T> }`
  and `ListBuffer<T> { data: Ptr<T> }`; SPEC §8.10 shows the fixed twin
  `coll struct Fixed<T, N> { data: T[N] }`.
- That shape **is** the ownership fact, and the compiler already derives it:
  `coll_scaffold::coll_storage_mode` (`:40`) classifies `Ptr<T>` →
  `HeapGrowable`, `T[N]` → `InlineFixed`; `derive_sequence_member` (`:430`) finds
  the sequence member through one level of nesting.
- The backend already consumes it as a fact table: `ctx.coll_storage`
  (`context.rs:370`), read by `is_heap_coll` (`mod.rs:10496`).

So the defect is **not** a missing declaration surface. It is that the derivation
lives *inside the backend* (`coll_scaffold`), so the frontend/HIR passes cannot
see it and re-derive the same fact by type name. Three implementations of one
question, all of them guesses, next to a precise derivation they cannot reach.

**Therefore: lift `coll_storage_mode` into shared frontend territory and let the
three consumers read it. Do not add a parallel property for collections.**

| Option | Shape | Verdict |
|---|---|---|
| **1. Lift the existing derivation** (recommended) | move/relocate `coll_storage_mode` + `derive_sequence_member` so frontend and backend share one call; expose `owns_heap_storage(ty)` answering from coll storage shape | No new language surface; the answer is the one SPEC §8.10 already states; adding a new collection shape is already a declaration |
| 2. Duplicate the derivation in the frontend | re-implement shape classification in `analysis/` | Rejected — MLIR's diverging-implementations warning (`B1.3`) is exactly this failure |
| 3. New `spec Owns: Heap` property | parallel declaration for collections | Rejected *for collections*: it would be a second, possibly disagreeing statement of what the sequence member already says |

**`String` is the one genuinely unrepresented case.** It is a primordial
(`type_universe/mod.rs:529-560`), never a `coll`, and its storage is
`[len][bytes][NUL]` behind a pointer word. This is where the owner's "extend the
spec surface to declare precise semantics" applies: either

- declare it like a coll (make `String` a `coll`-shaped declaration, which
  interacts with `--no-stdlib` primordial status), or
- give the primordial a declared storage fact in the same vocabulary
  (`Ptr<Bit<8>>`-shaped), so no pass invents `n == "String"`.

That is a language decision, not a mechanical one, and it is the only place a
*new* declaration is needed.

**Depth is a separate decision, and deliberately not part of this migration.**
Today's classifier is shallow: an `obj` holding a `String` field is *not* treated
as owning storage (`owned_ty` only answers for `String` and `List`). Answering
transitively would change release insertion — real IR drift, not a refactor — so
the migration must preserve shallow semantics first (pins byte-identical) and
consider depth as its own planned change with its own measurement.

**Staged plan of action**

- **A. Inventory + predicate, no call-site changes.** Add
  `TypeUniverse::owns_heap_storage(ty) -> Option<bool>` (Option 1), seeded for
  `String` and registered for applied `List`, plus a **census test** that
  enumerates every type reachable as "owns storage" in the corpus and asserts a
  non-zero floor (a capability that classifies nothing is a gate inspecting
  nothing).
- **B. Equivalence proof before switching.** A test that, over every fixture, the
  capability predicate agrees with the current name checks. This is the
  cheap proxy for the zero-pin-drift criterion and fails loudly if the two
  disagree anywhere.
- **C. Switch `owned_storage`** (the 15+ sites) and `defn_liveness:924` to the
  predicate. Acceptance: **all 19 `.ir.skeleton` pins byte-identical**; tier1
  goldens unchanged; `memory_campaign` and the reclamation suites green.
- **D. Switch `enum_repr`'s `heap_owned_initializer`** to the same predicate (or
  document why its shape-based derivation is a different question). Same
  acceptance.
- **E. Doctrine record**: Rule 19 note in `backend-type-dispatch.md` or a short
  new `docs/architecture/type-capabilities.md`; `BUGS.md` entry closed;
  `AGENTS.md` reference index row.

**Invariants** (each with the test that pins it)

1. Every type the corpus treats as heap-owning answers `true`, and the census
   floor is non-zero. → `owns_heap_storage_census_floor`
2. The capability agrees with the legacy name checks on every fixture, before any
   call site is switched. → `capability_matches_legacy_classification`
3. A user-declared type that inherits `String` or `List` is classified as owning
   without a compiler change. → `inherited_owning_type_is_classified`
4. Switching the call sites emits **byte-identical IR**. → existing
   `ir_skeleton_sweep` (zero pin drift) + `tier1_corpus_compiles_links_and_runs`
5. No name-based ownership check remains in `src/hir/` or `src/analysis/`. →
   a grep assertion in the new capability test (positive floor: it must find the
   predicate and no `n == "String"` leftovers in those files).

**Explicitly not in scope:** the scalar-representation checks (`storage_class`,
`plugin/composite`) — a different question with a different (and legitimate)
answer; the `Self`/`Ptr` structural checks.

### Item 2 — measure, then retire in writing

Do **not** build the pass. Run the C3 measurement; if the set is empty (expected),
record in `2026-12-09-hardware-closure-and-allocation.md` that W3 is retired with
its evidence, keeping the retirement conditions for the day a non-escaping
consumer appears. Cite `sroa`/`mem2reg` (B3) so the reasoning is external too.

---

## Risks and failure modes (item 1)

| Risk | Why it matters | Mitigation |
|---|---|---|
| A type that owns storage is left undeclared | under-classification → **leak** (or worse, a missing release on the owned path) | census floor + inheritance test; the predicate's conservative direction documented (B2) |
| A type over-declares ownership | redundant release path → possible double-free | `memory_campaign` ASan; equivalence test before switching |
| `List` is not a universe entry (A3) | the predicate silently returns `None` for the most common collection | explicit applied-type branch + a test that classifies `List<Int>` |
| Property does not survive the normalizer | capability is always `None` → everything under-classified | the census floor fails immediately (that is the point of it) |
| Diverging implementation left behind | MLIR's warning (B1.3) | invariant 5's grep assertion |
| IR drift from a genuine semantic change | silent perf/correctness change | zero-pin-drift acceptance (A6) |

---

## Open questions for the owner

1. **`String`'s declaration.** It is not a `coll` and its storage is a
   primordial fact. Make it a `coll`-shaped declaration, or give the primordial a
   declared storage fact in the `coll` vocabulary? This is the only language
   surface the migration actually needs to extend.
2. **Where the lifted derivation lives** — a shared module next to
   `coll_scaffold` (backend-neutral), or on `TypeUniverse` so every pass has one
   entry point? Note `resolve_type` returns `None` for `Generic|Applied`
   (`resolve.rs:14-56`), so an applied `List<Int>` needs an explicit branch
   either way.
3. **`enum_repr`'s `heap_owned_initializer`** — fold it into the same predicate
   now, or record it as a different question (payload shape, not storage shape)?
4. **Depth**, as above: when, if ever, does an `obj` containing an owning field
   count as owning storage? Separate plan, separate measurement.
