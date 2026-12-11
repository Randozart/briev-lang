# Type facts: one `StorageClass`, derived from declarations

**Date:** 2026-12-10
**Supersedes:** the `spec Owns: Heap` proposal in
`2026-12-10-research-ownership-capability.md` (anti-doctrine: it would declare a
layout the language refuses to have) and part of the W3 item in
`2026-12-09-hardware-closure-and-allocation.md`.
**Status:** plan. No code changed.

---

## 1. The model, in one page

Briev has **no canonical layout**. The compiler picks the most efficient layout it
can manage. A pass or an author that must know something about a type's shape has
exactly three legitimate routes, and they are tiers of *fact*:

| Tier | Meaning | Examples | Where it lives |
|---|---|---|---|
| **Declared contract** | pinned by something outside the compiler | `String`'s `[len][bytes][NUL]`; `device` addresses; `Ptr` word | an ABI/representation table |
| **Derived structure** | a consequence of the declaration | `coll` + `Ptr<T>` ⇒ heap-owned; `coll` + `T[N]` ⇒ inline | derived (as today) |
| **Observed (frozen)** | may be *asked*, never assumed | `::Bytes`, `::Alignment`, `::Bits`, `::Endian` | the frame accessor, SPEC §17.2 |

Three rules follow, and together they are the whole plan:

- **R1 — Layout is asked, never assumed.** User code may not do layout arithmetic.
  A compiler intrinsic may use layout internally; it must never return an offset.
- **R2 — Capability is a descriptor field, never a type name.** The field already
  exists in the specification: **`StorageClass`** (SPEC §17.2).
- **R3 — Observation never influences materialisation.** Asking `::StorageClass`
  must not change what the compiler chose (§17.2: reflection "may not introduce
  new layout requirements"). Corollary: a *pass* never consults the frozen
  materialisation to decide anything — it asks the declared fact (§8).

**Two facts, not one** (§8): `owns_heap_storage` (semantic, invariant, drives
release insertion) is *not* `::StorageClass` (frozen per point, may answer
`NotMaterialized`). One predicate cannot serve both.

### Why `StorageClass` and not a new property

`spec/SPEC.md:4217` already lists descriptor fields:

```
Type, Ops, Effects,
Bytes, Bits, MaxBits, Alignment, Endian, StorageClass, AddressSpace, Addressable,
Name, Params, Returns, Arity, Loc, FnSpan, Doc, Hash, Contracts, Module, IsPure
```

and states "compile-time reflection occurs after semantic/layout freezing".
`StorageClass` is *specified but unimplemented*: the compiler's property lists are
`Length | Size | Count | Bytes | Bits | Capacity | Alignment | Type`
(`src/backend/llvm/emit_expr.rs:7246-7290`, `src/interpreter/eval.rs:1698`,
`src/analysis/reclamation/walk.rs:929`) — no `StorageClass`.

---

## 2. What the repo does today (evidence)

### 2.1 Three independent, name-based answers to one question

| Implementation | Site | Consequence |
|---|---|---|
| `is_string` / `is_list` / `owned_ty` | `src/hir/owned_storage.rs:506,510,514`; consumed at `:493,500,503,524,551,1007,1058,1641,1723,1772,1806,2064,2307,2431,2750` | drives release insertion, tail-loop ownership, static-return provenance |
| `Type::Custom(n) if n == "String"` | `src/analysis/defn_liveness.rs:924` | liveness/emission boundary |
| `heap_owned_initializer` | `src/analysis/enum_repr.rs:245`, `src/hir/enum_repr.rs:389` | enum payload storage |

Three answers, all guesses, for a fact the language names.

### 2.2 The derivation exists — inside the backend

`coll` is the declared surface (SPEC §8.10, `spec/SPEC.md:1711`): "the author
writes the storage shape (the one sequence member) and the compiler owns the
rest". `lib/std/collections.bv:99` declares `coll obj List<T> { inner:
ListBuffer<T> }` with `ListBuffer<T> { data: Ptr<T> }`; SPEC §8.10 shows
`coll struct Fixed<T, N> { data: T[N] }`.

The compiler already derives the fact:

- `coll_scaffold::coll_storage_mode` (`:40`) — `Ptr<T>` ⇒ `HeapGrowable`,
  `T[N]` ⇒ `InlineFixed`;
- `derive_sequence_member` (`:430`) — finds the sequence member through one level
  of nesting;
- `ctx.coll_storage` fact table (`context.rs:370`), read by `is_heap_coll`
  (`backend/llvm/mod.rs:10496`).

So the backend asks a derived fact, while three frontend passes guess the same
fact by name. **The defect is reachability, not missing knowledge.**

### 2.3 Phase ordering decides where `StorageClass` is computed

`src/compile.rs` phase order: type check `:534` → normalizer `:801` → analysis
(slice narrowing `:1081`, escape veto `:1085`, allocation strategy `:1115`,
dangling pointer `:1164`) → **layout optimization `:1267`** → codegen `:1385`.

The consumers run **before** layout optimization. Therefore the fact they need
must be available then:

- **`owns_heap_storage` is a SEMANTIC fact, derived from declarations** (coll
  member shape, primordial rows). It is available with the type universe and is
  read by every pass. This is the resolution of the "which phase?" question.
- **`StorageClass` is a FROZEN, per-point fact** and is *not* what a pass reads
  (§8). `Bytes`/`Alignment` are layout facts and live at layout freeze; storage
  class answers what the value ended up as, which may be `NotMaterialized`.

Earlier drafts conflated these; §8 records the split and why it is mandatory.

### 2.4 The single legitimate layout knowledge in reflection

`::Bytes` on a String is implemented as `load i64, ptr recv` — a header read
(`src/backend/llvm/emit_expr.rs:7245-7256`). That is correct and is *the* model:
the accessor owns the layout knowledge, callers ask. `::Alignment` is a
compile-time constant (`:7276`), which is the shape `::StorageClass` should have.

### 2.5 The measurement of doctrine violation

```
51 sites in lib/  contain  (x as Data) as Int  [+ 8]
```

e.g. `lib/glue/c/types.bv:56` (legitimate: the ABI layer),
`lib/std/os/fs.bv:208`, `lib/std/net/bytes.bv:87`, `lib/std/net/http.bv:362`.
Each asserts the frozen layout by hand. This is the ratchet's subject.

---

### 2.6 Findings from the decision review (2026-12-10)

Three checks settled the four open decisions:

- **`enum_repr::heap_owned_initializer` takes no `Type`.** Its signature is
  `(expr: &Expr, variants, defns)` (`src/analysis/enum_repr.rs:245-268`) and its
  consumer asks `returned && immutable && heap_owned` (`:196`). It answers
  *expression provenance about enum payloads* — a type-level predicate cannot
  answer it.
- **The HIR already carries type slots.** `HirTypeDefKind::Object { fields }` and
  `Struct { fields }` (`src/hir/program.rs:220-225`) plus `is_coll` (`:309`), and
  `HirProgram.type_defs`. Meanwhile `ResolvedType.fields` is always `vec![]`
  (`type_universe/mod.rs:171,190,526,567,664,703,740`), so the universe is the
  **wrong** home for the derivation.
- **Reflection returns Ints.** `::Alignment` emits `add i64 0, align`
  (`src/backend/llvm/emit_expr.rs:7276`), and `::Bytes` returns an Int. So
  `::StorageClass` is an integer discriminant, which makes its numbering
  quasi-ABI — hence the append-only config table and stdlib constants.

## 3. Stages

Each stage is independently valuable and independently gated. Stage 1–3 are the
**zero-drift half**: the predicate must return what the name checks return today,
so the only acceptance evidence needed is that nothing changes.

### Stage 1 — `owns_heap_storage`, the semantic predicate (no call-site changes)

- Move the coll storage derivation to a place both frontend and backend can call.
  No behaviour change: it is the same function, relocated so both sides reach it.
- Add the **ownership** predicate:

  ```rust
  /// Does a value of this type own a heap block that it is responsible for?
  pub enum Ownership { Owned, Inline, Borrowed, Unknown }

  /// Slots of a declared type, one level at a time (the caller supplies the view).
  pub trait SlotSource { fn slots_of(&self, name: &str) -> Option<&[(String, Type)]>; }

  pub fn owns_heap_storage(ty, slots: &impl SlotSource) -> Ownership
  ```

  answering:
  - `coll` HeapGrowable ⇒ `Owned`; `coll` InlineFixed ⇒ `Inline`;
  - primordials ⇒ their declared row (`String` ⇒ `Owned`) from the **primordial
    ownership table** (see the caveat below);
  - `Type::Applied("List", _)` ⇒ `Owned` via its `coll` declaration (note:
    `resolve_type` returns `None` for `Generic|Applied`,
    `src/type_universe/resolve.rs:14-56`, so applied types need an explicit
    branch);
  - anything else ⇒ `Unknown` — and `Unknown` must never be read as `Inline`
    (invariant 7).

  Naming note: this is **not** `StorageClass`. It answers "is this value an
  owner", which survives materialisation; `::StorageClass` answers "what did the
  compiler make of it", which may be nothing (§8).

  **Where the slots come from — the research resolved this (§2.6).** No universe
  change and no new plumbing:
  - HIR: `HirProgram.type_defs` + `HirTypeDefKind::Object/Struct { fields }`
    (`src/hir/program.rs:220-225`) and `is_coll` (`:309`) — so
    `owned_storage::insert_releases(&mut hir, …)` can call the predicate directly.
  - backend: `ctx.struct_types` (`src/backend/llvm/context.rs`), which
    `coll_scaffold` already consumes.
  - `TypeUniverse` is **not** the home: `ResolvedType.fields` is always `vec![]`
    (`type_universe/mod.rs:171,190,526,567,664,703,740`), so sharing through it
    would mean populating it first — a bigger change than the refactor it serves.

  **The one surviving name, stated honestly:** `String` is a primordial with no
  `HirTypeDef`, so it is a row in a *declared primordial ownership table*
  (`String ⇒ Owned`), beside where `Int`/`Bool` are already listed
  (`src/analysis/storage_class.rs:246`). That is confined primordial knowledge —
  not a per-pass guess — and "zero names" is unachievable while primordials are
  compiler-named.
- **Files:** new `src/analysis/coll_storage.rs` (the shared derivation + the
  primordial table); `src/backend/llvm/coll_scaffold.rs` (import, delete the moved
  bodies); `src/hir/owned_storage.rs` (a `SlotSource` impl over `type_defs`, used
  in Stage 3).
- **Gate**: `ownership_census_floor` — over the corpus, the predicate returns
  a non-`Unknown` answer for every type the legacy checks call owned, and the
  census is non-zero (a capability classifying nothing is a gate inspecting
  nothing).

### Stage 2 — implement `::StorageClass` (SPEC §17.2)

- Add `StorageClass` to the reflection property lists
  (`src/backend/llvm/emit_expr.rs`, `src/interpreter/eval.rs`,
  `src/analysis/reclamation/walk.rs:929`, `src/analysis/defn_liveness.rs:760`).
- Arms: `HeapGrowable`, `InlineFixed`, and **`NotMaterialized`** (the compiler
  removed the collection — the arm the owner's objection requires), plus
  `Unknown` while the derivation is incomplete. `NotMaterialized` and `Unknown`
  must be **distinct**: "there is no storage" is not "I could not tell".
- Emit it as a **compile-time constant**, like `::Alignment`
  (`emit_expr.rs:7276`) — never a load. (Contrast `::Bytes` on a String, which
  *does* load the header: `emit_expr.rs:7245-7256`.)
- **Representation is an Int discriminant, append-only.** Reflection returns Ints
  today (`::Alignment` is `add i64 0, align`), so the value is an integer; that
  makes its numbers quasi-ABI. Therefore:
  - the arm→number table lives in config (`config/storage-class.toml`) and is
    **append-only** (never renumber), the same discipline as
    `config/syscall-table.toml`. **Landed as 4 arms; Stage 2b adds `Static`**;
  - stdlib exposes named constants (`StorageClass.HeapGrowable`, `…InlineFixed`,
    `…NotMaterialized`, `…Unknown`) so no author hardcodes a number —
    **not yet added: see Stage 2b**;
  - a gate keeps table and enum in sync: `storage_class_table_matches_variants`
    (every compiler variant has a row; no row lacks a variant).
  Do **not** invent a symbolic-value channel for this — the machinery does not
  exist and an Int plus named constants is enough for a classification.
- **Files:** the four property lists above; the derivation produced in Stage 1
  gains a materialisation view consulted after strategy assignment
  (`src/analysis/allocation.rs` already computes `AllocStrategy` per `Alloc#`,
  and `coll_storage`/`ctx.coll_storage` records the shape).
- **Gates**: `storage_class_reflection_is_compile_time` — the emitted IR for
  `t::StorageClass` is an `add i64 0, <n>` constant, no `load`;
  `storage_class_reflection_agrees_with_materialisation` — the reported arm equals
  what the strategy/shape derivation says for that value;
  `storage_class_may_be_absent` — a scalarised `coll` reports `NotMaterialized` and
  the program still compiles; `storage_class_table_matches_variants` — table ↔
  enum sync.

### Stage 2b — correct the arm set (append-only) and record the String decision

Two things were settled after the discussion of Briev's philosophy, and both are
cheap **now** and expensive later: the table is append-only, and no `lib/` code
reads the property yet.

**B1 — the mapping is factually wrong for two cases; fix it, do not document
around it.**

- A string **literal** points at `.rodata`. `NotMaterialized` claims there is no
  storage, which is false: the storage exists and was materialised at compile
  time. Add **`Static` (n = 5)**: *storage exists at compile time; not owned by
  the program.*
- A **scalar** reports `NotMaterialized` today, but its storage is inline in the
  value. Map it to **`Inline`**.

The result is that one ask answers the question with consequences — *may I free
this?*:

| arm | meaning | freeable |
|---|---|---|
| `Inline` (2) | storage is part of the value: scalars, inline `T[N]`, SSO | no separate free |
| `HeapGrowable` (3) | an allocated growable block **the program owns** | yes |
| `NotMaterialized` (1) | the compiler folded the value away / never built storage | nothing to free |
| `Static` (5, new) | compile-time storage: string literals, globals | **not yours** |
| `Unknown` (4) | the classifier could not tell | conservative |

- **Do not add `Borrowed` or `Device` arms.** Those are *ownership* categories,
  not materialisation; a borrowed view's shape is still heap-backed or static.
  Adding them now would recreate the conflation this plan removes. Trigger to
  revisit: the borrowed-views wave, when a view must report both where it points
  and who owns it — and then it is a second property, not more arms.
- **Test changes:** `scalar_reports_not_materialized` becomes
  `scalar_reports_inline`; add `storage_class_static_for_literals` (a literal
  reports `Static`, and `HeapGrowable` for an `Alloc#` value is unchanged).
  `config/storage-class.toml` gains the `Static = { n = 5 }` row and
  `storage_class_table_matches_variants` enforces it.

**B2 — `String` stays a value; record it as a retirement-gated decision, not a
taste-vote.** (Rule 24: an existence decision carries the conditions that would
end it.)

> **Decision (2026-12-10).** `String` remains a **value** (one pointer-word
> handle) whose representation is an **ABI-tier contract**, not a `coll`
> derivation. Reasons: its value is a word, not a struct (`type_universe/mod.rs`
> seeds it flexible-width with `base: Data`), its handle *is* the header
> (`str_to_c` returns `handle + 8`), and making it a `coll` would move the length
> word into compiler-managed struct slots — breaking the C ABI, `glue/c.bv`, and
> B0. **Reopening requires either** (a) a foreign consumer that can accept a
> struct-valued `String`, **or** (b) the C boundary moving to a view-based API
> (`Bytes`-style) so `handle + 8` no longer exists. Absent those, it is a
> language+ABI migration paid for uniformity alone.

**B3 — the byte projection (`Bytes#`-style view) is its own named step, before
Wave 2.** It needs no `borrow` annotation: it returns a `ByteBuf`-shaped *value*
whose pointer is the String's data region, computed in codegen where the layout
is known. #230 shows the shape is expressible today; the `+ 8` is what must move
into the compiler. This is what lets the layout-arithmetic count actually fall,
and it gives Wave 2 a projection to make borrowed instead of inventing one.
Not part of Stage 2b's gates — it is the first task of the projection step.

**B4 — known limitation found while implementing (recorded, not hidden).**
`::StorageClass` is emitted at the USE site, where a value bound to a local is
just `Identifier("s")`. The fact therefore cannot be read from the expression; the
fallback is `fun.alloc_strategies`, keyed by **register name** — the very shape
Rule 26 names. The first attempt reported a literal as `HeapGrowable` because a
same-named register had a strategy recorded.

The mapping is therefore ordered shape-first (literal → `Static`, call →
`Unknown`, otherwise the map), which is exact for direct expressions and
conservative for locals. The real fix is a per-value provenance channel (record
the fact where the value is defined; read it at the accessor) — the same fix Rule
26 prescribes for `reg_type_cache`, to be built once rather than per accessor.
`BUGS.md` carries the OPEN entry. `storage_class_static_for_literals` uses the
direct form (`Print#("hello"::StorageClass)`), which is the exact case.

**Gates:** `storage_class_static_for_literals`, `scalar_reports_inline`,
`storage_class_table_matches_variants` (now 5 rows), and the existing three
unchanged. Plus: the decision record in `docs/architecture/type-facts.md` and
SPEC §17.2's arm list (append-only note).

### Stage 3 — switch the three guessers

#### Prerequisites landed 2026-12-11 (`7b69120dc`, `37c7596de`)

- `coll_storage::owned_kind` derives the release KIND (`Str` vs `Lst`) from the
  primordial table plus the declared coll shape. Two owned types need two
  releasers, and `owns_heap_storage` collapses that on purpose, so the kind is a
  separate derived fact rather than a widened predicate.
- `hir::type_shapes::HirShapes` implements `TypeShapes` from
  `HirProgram::type_defs`. Nothing implemented the trait before, which is why
  every pass re-derived shape from names.

#### Decision the switch must carry: `kind_of` is no longer total

`kind_of(ty) -> OwnKind` cannot fail today because its two inputs are name tests
(`String` → `Str`, everything else → `Lst`). After the switch it is derived, so it
can return `None` — and **both** available fallbacks are wrong at a release site:
picking `Lst` could call `coll_destroy` on a `String` header (corruption), picking
`Str` could free a coll object with the wrong primitive. `kind_of` is only reached
for values the pass believes are owned, so `None` there is an invariant violation,
not a normal case.

**Policy (decided, to implement in the switch):** the release path takes
`Option<OwnedKind>`; `None` emits NO release. That keeps `owned_kind`'s
conservative direction ("a classifier gap can skip an optimisation, never select
the wrong releaser"), so a gap produces a diagnosable leak rather than memory
corruption. Any gap the pins or `memory_campaign` reveal is then a derivation bug
to fix in `coll_storage`, not a guess to paper over in the pass.


- `src/hir/owned_storage.rs`: `is_string`/`is_list`/`owned_ty` deleted; the 15
  call sites call `owns_heap_storage`. **Never** `StorageClass` — the release/liveness
  decisions must rest on the declared fact, not the frozen materialisation
  (invariant 11).
- `src/analysis/defn_liveness.rs:924` switched.
- `src/analysis/enum_repr.rs:245` + `src/hir/enum_repr.rs:389`: switched **or**
  explicitly recorded as a different question (payload shape ≠ storage shape) —
  see §6 decision 1.
- **Files:** the three above (+ `src/analysis/allocation.rs` untouched, it is the
  escape veto's home and already reads provenance, not types).
- **Gate**: `ownership_switch_is_ir_identical` — the whole
  `HIGH_RISK_FIXTURES` `.ir.skeleton` set (19 pins) byte-identical, tier1 goldens
  unchanged, `memory_campaign` + reclamation suites green. Any pin movement means
  the predicate disagrees somewhere and the switch must stop.
- **Gate**: `no_name_based_ownership_checks` — a grep assertion (positive floor:
  it must find the predicate, and must find no `n == "String"`/`n == "List"` in
  `src/hir/owned_storage.rs` or `src/analysis/defn_liveness.rs`).

### Stage 4 — layout-arithmetic census and ratchet

- Classify the 51 sites: ABI/legitimate (the foreign-facing layer), vs
  should-ask (`::Bytes`/`::Length`/`::Alignment`), vs should-be-a-projection.
  Record the classification in the plan.
**Timing: the ceiling is measured AFTER the PR queue lands (§14).** Two open
PRs (§14) add new layout arithmetic to `lib/std` (#229 rewrites JSON decoding with
`(text as Data) as Int + 8`; #230 adds `(body as Data) as Int + 8`). Setting a
ceiling before they merge would force an exemption for every incoming PR — the
ratchet must describe the post-merge tree.

- Add `layout_arithmetic_census_ratchet`, backed by
  `config/layout-arithmetic.toml`:
  - a **total** ceiling that may only decrease, plus a stale-record check (if the
    total is below the recorded ceiling the test fails until the ceiling is
    lowered — the width-literal ratchet's "a stale record is the thing this test
    refuses");
  - a `[files]` exemption list naming whole files **with a one-line reason**; the
    foreign-facing layer is genuinely per-file (`lib/glue/c/types.bv`);
  - **deliberate deviation from `tests/width_literal_ratchet.rs`:** that gate is
    per-file, which here would trip on a pure move of a function between files.
    Layout arithmetic is function-shaped, so the ceiling is a total and the
    exemptions are whole files.
- **Not** in this stage: *reducing* the count. The reductions land with the views
  work (Wave 2), which replaces the arithmetic with a projection.

### Stage 5 — documentation, in the same commit as the behaviour

- **SPEC** (the owner requires this explicitly):
  - **§8.10** (`:1711`) — add that a `coll`'s storage class is *derived from the
    sequence member*, and that this is the one fact passes may read without
    asking.
  - **§17.2** (`:4217`) — `StorageClass` moves from "listed" to "implemented";
    state its **phase**: computed with semantic analysis, before layout freezing,
    because it is a structural fact, unlike `Bytes`/`Alignment`.
  - **§14.1** (`:3568`) — **correctness fix**: `borrow`/`consume`/`owned`/
    `borrowed<source>` are presented as strategy keywords that "must compile even
    with `--no-stdlib`". They have **no parser or AST support** (verified: zero
    occurrences in `src/parser/`, `briev-verify/src/ast/`), and `config/alloc-strategies.dbvl`
    contains allocation strategies, not ownership categories. Mark them **staged /
    not implemented** so the SPEC stops claiming conformance it does not have.
  - **§14.3** (`:3625`) — already updated by W3′ (the release-contradicts-escape
    error arm); cross-reference `StorageClass` as the source of "does this value
    own storage".
- **SPEC header** (`:4`) — the "implementation conformance is staged" line stays,
  but the newly-honest §14.1 markings must be consistent with it.
- `docs/architecture/backend-type-dispatch.md` (or a new
  `docs/architecture/type-facts.md`) — the three-tier model, R1/R2, and the
  phase rule.
- `BUGS.md` — close the `owned_storage` Rule 19 entry.
- `AGENTS.md` reference index — one row for the new doc.

---

## 4. Invariants

1. **Every owned type is classified, and the census is non-zero.**
   → `ownership_census_floor`
2. **`owns_heap_storage` agrees with the legacy name checks on every fixture**
   before any call site is switched. → `ownership_matches_legacy_classification`
3. **`::StorageClass` is a compile-time constant** (never a runtime load).
   → `storage_class_reflection_is_compile_time`
4. **The reflection value and the materialisation derivation agree** at the same
   point (they are the same fact asked twice — *not* the ownership predicate,
   which is a different question, §8).
   → `storage_class_reflection_agrees_with_materialisation`
5. **Switching the consumers emits byte-identical IR.** → existing
   `ir_skeleton_sweep` (19 pins, zero drift) + `tier1_corpus_compiles_links_and_runs`
6. **No name-based ownership check survives** in the switched files.
   → `no_name_based_ownership_checks`
7. **`Unknown` is never read as `Inline`.** A type the classifier cannot place must
   keep today's conservative behaviour, not acquire a release. → folded into
   invariant 5 (a wrong `Unknown` mapping shows up as pin drift) plus a unit test
   `unknown_is_not_inline`.
8. **Layout arithmetic in `lib/` only decreases**, with a non-empty legitimate
   allowlist. → `layout_arithmetic_census_ratchet`
9. **A dematerialised owner leaves no release behind.** A program whose `coll`
   the compiler inlines/scalarises emits no heap allocation for it **and** no
   release call for it (dead code, not a call on a value that has no allocation).
   → `dematerialised_owner_release_is_dead_code`
10. **`::StorageClass` may be absent.** It is an ordinary value that may be the
    `NotMaterialized` discriminant; no branch on it is required to compile.
    → `storage_class_may_be_absent`
11. **No pass reads the frozen materialisation.** Release/liveness decisions use
    `owns_heap_storage` only, so optimisation cannot become order-dependent on
    reflection. → `passes_do_not_read_storage_class` (a grep assertion over
    `src/hir/`, `src/analysis/` — positive floor: the predicate is found)
12. **A user-declared owning type needs no compiler edit.** A `.bv` type that
    is a `coll` with a `Ptr<T>` sequence member answers `owns` without touching
    Rust. → `user_coll_is_classified_without_compiler_change`
13. **The discriminant table and the compiler enum stay in sync.** Every arm has
    exactly one row in `config/storage-class.toml`, and no row lacks an arm
    (append-only: numbers are never reused or renumbered).
    → `storage_class_table_matches_variants`
14. **A literal reports `Static`, not `NotMaterialized`** — compile-time storage
    exists and the program does not own it. → `storage_class_static_for_literals`
15. **A scalar reports `Inline`, not `NotMaterialized`** — its storage is part of
    the value. → `scalar_reports_inline`

### Acceptance bar

The plan is done when, **at the same commit**, all of the following hold:

- the 19 `HIGH_RISK_FIXTURES` `.ir.skeleton` pins are byte-identical to the
  pre-change pins (the refactor changed no emission);
- `src/hir/` and `src/analysis/` contain no type-name ownership check;
- `::StorageClass` answers as a compile-time constant and can answer
  `NotMaterialized` without breaking a program;
- `lib/`'s layout-arithmetic count is recorded and may only fall;
- SPEC §17.2 describes `StorageClass` as implemented with its phase and its
  `NotMaterialized` arm, SPEC §14.1 no longer claims the `borrow` family compiles,
  and SPEC §8.10 states that `coll` storage class is derived;
- `gate.sh quick` passes (with `--timeout-seconds 3200`) and the conformance
  complement passes.

Two of those are *contract* obligations rather than code obligations: the SPEC
correction (§14.1) and the derivation statement (§8.10). They are not optional,
because the SPEC is the normative authority and a stale claim there is how the next
implementer gets misled — which is exactly what §14.1 did to this investigation.

---

## 5. Out of scope (stated, not hidden)

- **Borrowed views** (`borrow`/`borrowed<source>`): the structural fix for the
  copy-to-own pressure and the eleven UAFs found today. It needs parser, AST,
  typechecker lifetime sources, and reclamation — its own plan (Wave 2). This plan
  only makes the `Owned` cell correct and reserves **`Ownership::Borrowed`** — the
  *predicate* cell, which the release passes will one day produce. It does **not**
  add a `Borrowed` *arm* to `::StorageClass`: that accessor reports
  materialisation, not ownership (Stage 2b, B1).
  **Prerequisite now satisfied:** SPEC §14.1 records the family as
  specified-but-unimplemented, so Wave 2 implements a declared surface rather
  than inventing one. Stage 2b's projection (B3) gives it a target to make
  borrowed.
- **Composition depth**: does an `obj` containing an owning field own storage?
  Today's classifier is shallow; answering transitively changes release insertion
  and is therefore a semantic change, not a refactor. Measure first, plan
  separately.
- **`String`'s representation contract**: whether it becomes a
  `coll`-shaped declaration or a row in a Briev-authored representation table
  (adjacent to, not inside, `config/abi/*.dbvl`, which are per-target ABI cores).
  It is already an `OwnedHeap` type for this plan's purposes.
- **Reducing the 51 sites**: ratchet only.
- **The materialisation taxonomy beyond what reflection answers**: naming every
evidence shape (`HeapGrowable` / `InlineFixed` / `Columnar` / `NotMaterialized`)
and deciding which are observable. Stage 2 ships only the arms the current
strategies actually produce, plus `NotMaterialized` and `Unknown`.
- **The allocation-lifting pass** (parent plan W3): retired-in-writing once the
measurement in that plan's §C3 is run. Nothing here depends on it, and its
licensing fact (non-escaping ⇒ already `Alloca`/`Inline`/`Arena`) is untouched by
`StorageClass`.

---

## 6. Decisions (settled 2026-12-10)

1. **`enum_repr::heap_owned_initializer` — different question; leave the code.**
   *Evidence:* it takes `(Expr, variants, defns)`, no `Type` (§2.6). It decides
   whether a returned *local's initializer* carries an enum heap image.
   *Action:* document "payload provenance ≠ storage class" in `type-facts.md`;
   no code change, nothing in Stage 3 depends on it.
2. **The derivation lives in `src/analysis/coll_storage.rs`, over a `SlotSource`.**
   *Evidence:* HIR has `type_defs` + `Object/Struct.fields` + `is_coll`; the
   backend has `ctx.struct_types`; the universe has neither
   (`ResolvedType.fields` is empty).
   *Action:* the shared function takes the slot view; HIR and backend each supply
   their own; **no `TypeUniverse` delegate** (dropped from Stage 1).
3. **Stage 4 uses `config/layout-arithmetic.toml` with a TOTAL ceiling + per-file
   exemptions, not the per-file-budget shape of `config/width-literals.toml`.**
   *Reason:* layout arithmetic is function-shaped, so a per-file budget would trip
   on a pure move of a function between files. Total + whole-file exemptions
   (each with a reason) is move-robust, and the foreign-facing layer is genuinely
   per-file.
4. **The absent arm is `NotMaterialized`, and the value is an append-only Int
   discriminant.**
   *Reason:* `NotMaterialized` is true whether the compiler removed the collection
   or never needed it — `Dematerialized` asserts a history that may not have
   happened, and `None` reads as a null. It is kept **distinct from `Unknown`**
   ("there is no storage" vs "I could not tell"). Reflection returns Ints, so the
   arm→number table lives in `config/storage-class.toml`, is append-only (the
   syscall-table discipline), and is exposed to authors as stdlib constants
   (`StorageClass.HeapGrowable`, …) so nobody hardcodes a number.

---

## 7. Risks

| Risk | Why it matters | Mitigation |
|---|---|---|
| Predicate disagrees with the name checks somewhere | silent release change → leak or double-free | Stage 1's equivalence test *before* any switch; Stage 3's zero-pin-drift |
| `Unknown` mapped to `Inline` | an owned value acquires no release → leak | explicit `Unknown` arm + `unknown_is_not_inline` |
| Applied types (`List<Int>`) fall through `resolve_type` | the commonest collection is mis-classified | explicit applied-type branch; `List<Int>` in the census |
| Relocating `coll_scaffold` changes backend behaviour | IR drift in every collection program | pure move + zero-pin-drift gate |
| The 51-site ratchet pressures hiding arithmetic behind helpers | gate games | count the pattern, not the semantic; classify before ratcheting |
| SPEC claims outrun implementation | conformance theatre — the §14.1 finding | Stage 5 corrects §14.1 to say "staged"; the SPEC is the contract |

## 8. Amendment — 2026-12-10 (owner): two facts, not one

**The objection.** Even after `coll` is declared, the compiler may decide the
collection never needs to exist — the program only needed something that
*behaved* like one for part of its life. Scalar replacement, inline storage,
columnar pooling and SROA all do exactly that (`sroa`: "transforms the
individual alloca instructions into nice clean scalar SSA form",
<https://llvm.org/docs/Passes.html>). So `foo::StorageClass` may legitimately
answer **"there is no storage"**.

That invalidates the plan's single-predicate design. There are **two different
questions**, and one answer cannot serve both:

| Question | Kind of fact | Used by | Can it be absent? |
|---|---|---|---|
| **Does this value own a heap block?** | semantic, from the declaration | release insertion, escape veto, liveness | **no** — it is a property of the declared value |
| **What did this value end up as?** (`StorageClass`) | frozen, per point | the author, projections, intrinsics | **yes** — "dematerialised" is a real answer |

Naming: the internal predicate is **`owns_heap_storage`** (work item 1).
`StorageClass` is the reflective, per-point answer (work item 2) and gains a
**`NotMaterialized`** arm alongside `HeapGrowable` / `InlineFixed`.

### R3 — reflection never influences materialisation

Already implied by §17.2 ("reflection-driven specialization may inspect the
frozen descriptor but may not introduce new layout requirements that invalidate
the freeze"), but now load-bearing: an author asking `::StorageClass` must not
change what the compiler chose. Otherwise observation has a side effect, and
`::StorageClass` becomes an accidental strategy keyword — the thing Rule 2
forbids.

### Consequence: the release decision precedes materialisation, and that is fine

`src/compile.rs` runs the analysis passes (`:1115` allocation strategy, `:1165`
dangling pointer) **before** layout optimization (`:1267`). So release insertion
decides on the **declared** ownership — correct, and stable. If the value is
later dematerialised, the inserted release becomes dead and must be **eliminated
as dead code, never emitted as a call on a value that has no allocation**. That
is an invariant with a test, not a hope.

### Plan deltas

- **Stage 1** produces `owns_heap_storage` (semantic). `StorageClass` is not a
  by-product of it.
- **Stage 2** implements `::StorageClass` with the `NotMaterialized` arm, and a
  test that a scalarised `coll` reports it.
- **Invariant** added: `dematerialised_owner_release_is_dead_code` — a program
  whose `coll` the compiler inlines/scalarises emits no heap allocation for it
  **and** no release call for it.
- **Invariant** added: `storage_class_may_be_absent` — the typechecker accepts
  `::StorageClass` as an ordinary value that may be the `NotMaterialized`
  discriminant; no branch on it may be required to compile.
- **§5 out of scope** grows: naming and implementing the materialisation
  taxonomy (`HeapGrowable`/`InlineFixed`/`Columnar`/`NotMaterialized`) beyond what
  the reflection answers today.

---

## 9. Verification protocol (per stage)

Use the repo's own gates; "it builds" is not evidence. Every stage commits
separately so a regression is attributable.

| Stage | Commands |
|---|---|
| 1 | `cargo build --lib`; `cargo test --lib storage_class`; the lib/ census loop recorded below; `praetor validate --warn --target src/analysis` (and the temp-dir trick for a single file) |
| 2 | `cargo test --test escape_free_ownership` (unchanged); the reflection tests (`storage_class_reflection_is_compile_time`, `…agrees_with_materialisation`, `…may_be_absent`, `storage_class_table_matches_variants`); `cargo test --lib` (interpreter parity must not move) |
| 3 | **decisive**: `cargo test --test ir_skeleton` (19 pins byte-identical), `cargo test --test daily_use_smoke tier1_corpus` (goldens), `cargo test --test memory_campaign`, `cargo test --test reclamation_runtime`, `cargo test --test hir_reclamation_parity`, `cargo test --test publish_reclamation` |
| 3 (gate) | `bash scripts/gate.sh quick --timeout-seconds 3200` (the internal default is 1800 s and the tier1 corpus alone takes ~1200 s) then the complement quick excludes: `cargo nextest run -p briev-compiler --lib -E 'test(~conformance_sweep)' --no-tests fail` |
| 4 | `cargo test --test layout_arithmetic_ratchet` + the recorded classification file |
| 5 | prose-only checklist: check every changed link/anchor and re-run any command whose invocation the docs changed |

**Census definition** (Stage 1's floor, reusable in Stage 4): a test walks every
`.bv` under `lib/` and `tests/tier1`, parses it, and asks the predicate about every
declared type; it asserts (a) the count of `Owned` types is non-zero, (b) every type
the legacy `is_string`/`is_list` calls owned answers `Owned`, and (c) no type answers
`Unknown` that is later consumed as if it were `Inline`. Bash replication for spot
checks (as used 2026-12-10): `for f in lib/std/*.bv lib/std/*/*.bv lib/glue/*.bv; do
./target/release/brievc memcheck "$f"; done`.

Operational notes learned the hard way today:

- `ir_skeleton` regenerates with `UPDATE_SKELETONS=1`, and that run **skips its own
  verdict** by design — always follow it with a plain run before believing green.
- A new test suite only runs per-commit if it is listed in
  `scripts/gate_selection.py::QUICK_INTEGRATIONS`; add it in the same commit.
- `gate.sh full` currently has pre-existing red (width-literal ratchet, GPU/wasm/
  RBV suites); use the per-suite evidence above, not a full-gate colour, as the
  acceptance signal — and do not "fix" the ratchet by raising its budget.
- Land with `git fetch` + `git push origin HEAD:main`; never amend; never
  `git checkout --`.

## 10. Documentation and provenance (Rule 13 / Rule 16)

Every one of these lands **in the same commit as the behaviour it describes**:

| Artifact | What must change |
|---|---|
| `src/hir/owned_storage.rs` | `is_string`/`is_list`/`owned_ty` doc comments deleted; the predicate's new home carries when/why/which-pattern/how-to-undo. The 15 call sites lose any comment that names a type. |
| `coll_scaffold` relocation | Preserve the `coll_storage_mode` / `derive_sequence_member` comment blocks **verbatim**, with a provenance line: moved 2026-12-10, why (frontend passes could not reach it), and how to undo. |
| new `docs/architecture/type-facts.md` | the three tiers, R1–R3, the phase rule (storage class is semantic; `Bytes`/`Alignment` are layout), the two-fact split, the dematerialisation consequence |
| `spec/SPEC.md` §8.10 | `coll` storage class is **derived** from the sequence member and is the one fact a pass may read without asking |
| `spec/SPEC.md` §14.1 | **correction**: `borrow`/`consume`/`owned`/`borrowed<source>` are **staged, not implemented** — no parser/AST support exists, and `config/alloc-strategies.dbvl` holds allocation strategies, not ownership categories |
| `spec/SPEC.md` §14.3 | cross-reference `owns_heap_storage` as the source of "does this value own storage"; the release-contradicts-escape error already landed |
| `spec/SPEC.md` §17.2 | `StorageClass` implemented; its **phase** stated; the **five** arms documented (`Inline`, `HeapGrowable`, `NotMaterialized`, **`Static`**, `Unknown`) with `NotMaterialized` ≡ "no storage was made" and `Static` ≡ "storage exists, not yours"; R3 stated; the append-only table (`config/storage-class.toml`) and the stdlib constants named as the author-facing surface |
| `docs/architecture/type-facts.md` | + the **String-as-`coll` retirement-gated decision** (Stage 2b B2), and the arm→"may I free this?" reading table |
| `BUGS.md` | close the `owned_storage` Rule 19 entry with the commit; note the two spec'd-but-unimplemented surfaces found (`StorageClass`, `borrow` family) |
| `AGENTS.md` | one Reference Index row for `type-facts.md` |
| this plan | execution record: census numbers, pin-drift result, decisions taken |

## 11. External references

- **MLIR Interfaces** — <https://mlir.llvm.org/docs/Interfaces/>: capabilities
expressed per type/op and queried generically ("without encoding specific
knowledge about the exact operation or dialect involved"); external models for
types you do not own; `declarePromisedInterface` turns a missing registration into
an error rather than a silently wrong answer.
- **Rust `needs_drop`** — <https://doc.rust-lang.org/std/mem/fn.needs_drop.html>:
a capability query with a **specified direction of conservatism** ("may return
true for types that don't actually need to be dropped… if this function actually
returns false, then you can be certain dropping T has no side effect"). The
precedent for stating which way `Unknown` may err.
- **LLVM passes** — <https://llvm.org/docs/Passes.html>: `sroa` ("transforms the
individual alloca instructions into nice clean scalar SSA form"), `mem2reg`,
`argpromotion` — the proof that materialisation is optional, which is why
`NotMaterialized` must be an arm.
- **Local contract** — `spec/SPEC.md:4` ("implementation conformance is staged"),
`:1711` §8.10, `:3154` (`::Length` is the stored byte count), `:3568` §14.1,
`:3625` §14.3, `:4217` §17.2.

## 12. Traceability — every point from the discussion

| Raised | Handled |
|---|---|
| "Briev has no canonical layout" | §1 R1; §8 |
| "ask the compiler via the frame accessor" | §1 tier 3; Stage 2; §2.4 (`::Bytes` reads the header — the model case) |
| "intrinsics know it, so they're safe-ish" | §1 R1 (consume internally, never export an offset) |
| "we invented `coll` for this" | §2.2; Stage 1 lifts its derivation instead of inventing a property |
| "String is uncomfortable; types as operations" | §8 two-fact split; §5 reserves `String`'s representation contract |
| "`frgn` in your example — is it only FFI?" | §3 Stage 5 + §10: SPEC §14.1 correction — the `borrow` family is **not implemented at all** |
| "51 layout assumptions" | §2.5; Stage 4 ratchet |
| "a declared coll may never materialise" | §8; invariants 9–11 |
| "observation must not change behaviour" | R3 + invariant 11 |
| "three guessers of one fact" | §2.1; Stage 3 |
| "zero-drift acceptance" | invariant 5 (19 pins byte-identical) |
| "make sure SPEC is updated" | Stage 5 / §10 (seven SPEC/anchor updates, one of them a correction) |
| "your recommendation on the representation" | String stays a value with an ABI-tier representation contract; byte access becomes a projection (Stage 2b B2/B3); SPEC §8.10 records the derivation, §17.2 the contract |
| "the caveats" | Stage 2b: `Static` arm added (literals were mis-reported as `NotMaterialized`), scalars remapped to `Inline`, and the String-as-coll decision recorded as retirement-gated rather than "not now" |
| "open PRs to fold into the next leg" | §14: two stacks identified (#227→#228 perf; #230→#229→{233,234} stdlib), ordering A → Stage 3 → B → ratchet, with per-PR gates and the two known traps |
| "the four open questions" | §6 (settled) with the evidence in §2.6: `enum_repr` is a different question; the HIR already carries slots; the ratchet is total-count + file exemptions; the absent arm is `NotMaterialized` with an append-only discriminant table |

---

## 13. Rollback

Stages 1–2 are additive (new function, new reflection property) and revert
cleanly. Stage 3 is the only behaviour-shaped change and is a mechanical
substitution at named sites; reverting restores the three helpers verbatim from
git. Stage 4 adds a gate and a classification file, nothing else.

---

## 14. PR queue: dependency stacks and ordering (2026-12-10)

Six open PRs from @odecode, inspected via `gh_pr_view` / `gh_pr_diff`. Two are
cut from **our** W3′ commit `fa78e51c1`, so they predate S1/S2/S5 and need a
rebase. The dependency structure decides the order, and it is not flat.

### Stack A — reclamation performance (#227 → #228)

- **#227** `perf/codebender-compile-time` (+72/−39): `analysis/reclamation.rs`,
  `reclamation/closed.rs`, `reclamation/storage.rs`, `resource_effects.rs`. Seeks
  the ordered field map instead of scanning every owner; caches global/external
  escape reachability per solved graph; borrows the callable table instead of
  cloning it. #228 says "merge #227 first".
- **#228** `perf/reclamation-storage` (+387/−356): **indexes storage by
  allocation** — raw stores, named fields, and their union per allocation — plus
  ordered sparse bit pages and `Rc`-shared immutable declarations.
  Measured: Codebender native build **15 min 03.79 s → 1 min 35.09 s**.

Architecturally #228 is Golden Rule 26 applied to reclamation (facts keyed by the
allocation, not by a name-keyed map), which is the same principle as this plan.
Its compile-time win also makes *our* verification loop cheaper, which is why it
goes first.

**Conflict surface with S1/S2/S5:** small. It does not touch
`src/hir/owned_storage.rs`. The only overlapping file is
`analysis/reclamation/walk.rs`, where S2 added `"StorageClass"` to the reflection
list — the diff is truncated before that file, so **verify at rebase**. That file
is a known trap: the HIR/AST lane-parity assert caught a one-sided list edit there
earlier today.

### Stack B — stdlib lane (#230 → #229 → {#233, #234})

- **#230** `feat/http-request-byte-body`: adds `StringBuilder` single-writer ops
  (`reserve_append_space`, `write_reserved_bytes`, `append_str_in_place`,
  `append_bytes_in_place`) and `http_request_bytes`, which takes a **borrowed**
  `ByteBuf` and lets the caller free the body immediately. Its own comment now
  states that the backing buffer "is allocated by `Malloc#` and is owned by the
  caller until it is freed or consumed by `into_string`".
- **#229** `fix/json-string-decoding`: **imports `builder_free` and
  `into_string` from `std/string_builder`** — i.e. it consumes #230's new
  surface, and rewrites `json_decode_escapes` with a bounded builder.
- **#233** (validated JSON field access by byte offset) and **#234** (reclaim
  discarded JSON trees) sit above #229.

So Stack B is a chain, not a set: **#230 must land before #229**, and #233/#234
after it.

### Ordering (and why)

1. **Stack A (#227, then #228)** — orthogonal to Stage 3, and it buys back build
   time we spend on every gate run.
   Gates: `ir_skeleton` zero-drift; `hir_reclamation_parity`,
   `publish_reclamation`, `reclamation_runtime`; `memory_campaign` (ASan);
   `escape_free_ownership`; and a lane-parity check on
   `analysis/reclamation/walk.rs`.
2. **Stage 2b** (append-only arm correction: add `Static`, scalars → `Inline`) —
   must precede Stack B, whose values are literal-backed and view-shaped; a wrong
   class would be baked in from the day those merge.
3. **Stage 3** (the `owned_storage` switch) — no PR touches
   `src/hir/owned_storage.rs`, so doing it here avoids rebasing the file I rewrite
   across ~25 sites.
4. **Stack B (#230 → #229 → #233/#234)** — stdlib, gated by the tier1 goldens.
5. **Projection step (B3)** — the `Bytes#`-style view, so the layout arithmetic
   starts falling instead of growing.
6. **Stage 4** — measure the layout-arithmetic ceiling on the post-queue tree;
   then add the ratchet. The projection step is what makes the ceiling fall;
   the ratchet only records that it may not rise.

### Evidence that the borrowed-views wave is about ergonomics, not possibility

`#230` implements a "borrowed body" **without** a `borrow` annotation: a contract
(`[body.len >= 0 && body.len <= body.cap]`) plus a caller that frees immediately.
That works today. It is also precisely the shape that a real borrowed return would
make *safe* rather than *conventional* — and the shape that `cstr_to_briev`
could not be written in once a projection replaced the header arithmetic. This
does not change the ordering; it confirms the wave's value (safety, not
expressiveness) and that it can wait behind Stage 3.

### Two checks to run on every Stack B merge

- **`escape_free_ownership`** — these PRs add frees (`builder_free(b); term
  entry;`, `Free#(ptr as Ptr)` inside `reserve_append_space`). Both shapes are
  *correct* (the freed value does not escape; a different value does), and the
  veto must stay silent. Worth adding `builder_free(b); term entry;` to the suite
  as an accepted case so a future tightening cannot reject it.
- **`layout_arithmetic_census_ratchet`** (once it exists) — Stack B *adds* sites;
  that is the argument for measuring the ceiling afterwards, and for prioritising
  the byte view over tightening the ratchet.

---

## 15. Execution record (2026-12-10)

**Landed: Stage 1 (`fc593abcd`), Stage 2 (following commit), Stage 5 (docs).**

- **Stage 1** — `src/analysis/coll_storage.rs` now owns the single derivation
  (`coll_storage_mode` + `derive_sequence_member`, moved verbatim out of
  `backend::llvm::coll_scaffold`, which re-exports them so every existing path
  works) plus `Ownership` and `owns_heap_storage(ty, &impl TypeShapes)`. The
  primordial table has exactly one row (`String ⇒ Owned`). Four unit tests:
  growable coll (incl. applied `List<Int>` and a user-declared `Queue`), inline
  `T[N]` coll, `String` owned vs `Int` `Unknown`, and `Unknown ≠ Inline`.
  **`ir_skeleton`: 19 pins byte-identical — the move changed no emission.**
- **Stage 2** — `StorageClassArm` (append-only discriminants) +
  `config/storage-class.toml` + the table-sync gate; the emitter answers from
  `fun.alloc_strategies` as a constant (`add i64 0, N`); the typechecker accepts
  the property and names it; the interpreter answers `Unknown` and says why; the
  four lane-parallel reflection lists carry the arm. Three end-to-end tests
  (heap ⇒ 3 with the constant in the IR, scalar ⇒ 1, a declared `List` ⇒ a valid
  arm). **The `HIR/AST keep_all` drift assert caught the first attempt**, where
  only the AST-side lists had the arm — exactly the class of bug it exists for.
- **Stage 5** — SPEC §8.10 (storage class is derived from the sequence member),
  §14.1 (**correction**: the `borrow`/`owned` family is specified, not
  implemented), §14.3 (ownership vs `::StorageClass`), §17.2 (`StorageClass`
  implemented, its phase, `NotMaterialized`, R3);
  `docs/architecture/type-facts.md`; `BUGS.md` Rule 19 entry moved to
  IN PROGRESS with the measured remaining scope; `AGENTS.md` index row.

**Not landed, with the measured reason.**

- **Stage 3 (the switch)** — `owned_storage` still uses its private
  `is_string`/`is_list`/`owned_ty`. Threading a `TypeShapes` view costs 7 helper
  signatures (`returns_owned`, `tail_loop_slot_representable`, `kind_of`,
  `owned_tail_params`, `is_fresh`) plus the `Pass` and `TailFactCtx` structs and
  ~20 call sites in a 3.6k-line pass. It is mechanical and the acceptance gate
  (19 pins byte-identical) is already proven to work — it was deferred for budget,
  not because the design is uncertain. **Next session's first task.**
- **Stage 4 (ratchet)** — the classification of the 51 sites was not done, and a
  ratchet without classification would set arbitrary exemptions. Deferred with
  Stage 3.

**A finding for the next session:** `kind_of` distinguishes `OwnKind::Str` from
list-ish, which is a *representation* distinction, not ownership. The switch must
keep that available (a `primordial_repr` row or an `owned_kind`), or release and
tail-loop behaviour changes silently.

### Next leg (ordered, §14)

0. **Housekeeping first.** Two artifacts of this session are still uncommitted:
   this plan (§14/§15 amendments) and the untracked research note
   `2026-12-10-research-ownership-capability.md`. Commit both. Then triage the
   three dirty code files left by another session
   (`backend/llvm/reclamation.rs`, `crash_regressions.rs`, `spirv/runner.rs`) —
   they make the width-literal ratchet read `+35` and make `gate.sh full`
   unusable as a signal. Do not discard them; they are not mine.
1. **Stack A (#227 → #228).** Rebase over `fc593abcd`..`4d95be8f8`. Gates: the
   reclamation suites, `memory_campaign`, `ir_skeleton` zero-drift,
   `escape_free_ownership`, lane-parity on `analysis/reclamation/walk.rs`.
2. **Stage 2b** — add `Static` (n=5), remap scalars to `Inline`, record the
   String-as-`coll` decision, add the two named tests. **Before Stack B**, whose
   values are literal-backed and view-shaped.
3. **Stage 3** — the `owned_storage` switch (the biggest item; keep `kind_of`'s
   Str-vs-List representation distinction).
4. **Stack B (#230 → #229 → #233/#234).**
5. **Projection step (B3)** — `Bytes#`-style view; the first real decrease in
   layout arithmetic, and Wave 2's target.
6. **Stage 4** — measure the ceiling on the post-queue tree, then add the
   ratchet.
