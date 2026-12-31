# Type facts: declared, derived, observed

**Added 2026-12-10** (plan `.opencode/plans/2026-12-10-type-facts-storage-class.md`).

Briev has **no canonical layout**. The compiler picks the most efficient layout it
can manage, and a declared collection need not exist at all — the compiler may
fold or inline it away. So "what is this type?" is never answered by assuming a
layout. There are exactly three legitimate sources of a type fact, and they are
different kinds of thing.

| Tier | Meaning | Examples | Where it lives |
|---|---|---|---|
| **Declared contract** | pinned by something the compiler does not control | `String`'s `[len][bytes][NUL]` (C ABI); `device` register addresses; `Ptr` word width (the target) | an ABI/representation row — `config/abi/*.dbvl` for per-target ABI, a declared representation row for a compiler-owned value contract |
| **Derived structure** | a consequence of the declaration | `coll` + `Ptr<T>` ⇒ growable heap block; `coll` + `T[N]` ⇒ inline array | derived, once — `src/analysis/coll_storage.rs` |
| **Observed (frozen)** | may be *asked*, never assumed | `::Bytes`, `::Bits`, `::Alignment`, `::Endian`, `::StorageClass` | the frame accessor, SPEC §17.2 |

## Representation follows the value

Two values of the same type can have different layouts. At each use, the
consumer must understand the representation the producer supplied or convert
it before use. This applies across calls, control-flow joins and changes of
storage within a function. See [SPEC §2.1](../../spec/SPEC.md#21-types-have-no-canonical-layout).

For example, one record may store a field inline while another holds a
reference to it. A projection must use the offsets and indirection of the
record it receives. If only the field's value is observable, the compiler
may pass that value directly and omit the record altogether. Any required
effects of constructing the record must still occur.

## The three rules

**R1 — Layout is asked, never assumed.** User code may not do layout arithmetic.
`(s as Data as Int) + 8` is the anti-pattern: it hardcodes the representation.
A compiler intrinsic may use layout internally; it must never *return* an offset,
or the pattern regrows around it.

**R2 — Capability is a descriptor field, never a type name.** The field already
exists in the specification: `StorageClass` (§17.2). Adding a new owning type
must be a declaration, not a compiler edit.

**R3 — Observation never influences materialisation.** Asking
`::StorageClass` must not change what the compiler chose (§17.2: reflection "may
not introduce new layout requirements"). The corollary is load-bearing: **a pass
never reads the frozen materialisation to decide anything.** Release and liveness
decisions read the declared fact.

## Two facts that look like one

This is the distinction the plan was built around, because conflating them
produces both leaks and false rejections:

| | `owns_heap_storage` | `::StorageClass` |
|---|---|---|
| Question | does this value own a heap block? | what did the compiler make of it *here*? |
| Kind | semantic, from the declaration | frozen, per point |
| May be absent | **no** | **yes** — `NotMaterialized` |
| Consumers | release insertion, liveness, the escape veto | the author, projections, intrinsics |
| Where | `src/analysis/coll_storage.rs` | emitted constant; arms in `config/storage-class.toml` |

`NotMaterialized` is a *real* answer, not an error: a `coll` the compiler folded
into scalars has no storage of its own at that point. It is kept distinct from
`Unknown` ("the compiler could not tell"), because the second must stay
conservative.

**The arms, and what they answer.** `InlineFixed` (storage is part of the value:
scalars, inline `T[N]`, SSO — no separate free), `HeapGrowable` (an allocated block
the program owns — freeable), `NotMaterialized` (the compiler folded the value away
or never built storage — nothing to free), `Static` (storage exists at compile
time: literals, globals — **not yours**), `Unknown` (cannot tell — must not be
assumed). Together they answer the one question with consequences: *may I free
this?* `Static` was added 2026-12-10 because reporting a literal as
`NotMaterialized` claimed there was no storage when `.rodata` holds a fully
materialised header.

**Per value at this point, not per origin.** A bare string literal is `Static`
(no allocation exists for it yet); `let s: String = "x"` is `HeapGrowable`
(the binding coerces the constant into an owned heap copy, `call ptr @malloc`).
Both are exact and they describe different values. Measured 2026-12-11 with
`BRIEV_SC_DEBUG=1`, which prints the register, its type, the recorded strategy and
the chosen arm at the emission site — the instrument that settled it.

**Consequence, with a test:** release insertion runs before layout optimisation
(`src/compile.rs`: analysis at `:1115`, layout at `:1267`), so it decides on the
*declared* ownership. If the value is later dematerialised, the inserted release
becomes dead and must be eliminated as dead code — never emitted as a call on a
value that has no allocation. `dematerialised_owner_release_is_dead_code` will
pin that.

## Phase: why storage class is semantic and `Bytes` is layout

- `owns_heap_storage` / `StorageClass`'s *class* is decided from declarations, so
  it is available with the type universe and before layout freezing. The passes
  that need it run there.
- `Bytes` / `Alignment` are target-dependent layout facts and are only valid
  after layout freezing — hence "compile-time reflection occurs after
  semantic/layout freezing" (SPEC §17.2).

## The one surviving type name

`String` is a compiler-owned primordial with no `.bv` declaration, so it appears
as one row in the declared primordial table (`primordial_ownership`,
`src/analysis/coll_storage.rs`), beside where `analysis::storage_class` already
lists `Int`/`Bool`. "Zero names" is unachievable while primordials are
compiler-named; the rule is: **confined to one declared table, never a per-pass
guess.**

## Extending this

- **New owning type** (a `coll` with a `Ptr<T>` sequence): nothing to do — the
  derivation answers from the declaration.
- **New materialisation shape**: add a `StorageClass` arm with a *new* number
  (append-only) and a row in `config/storage-class.toml`;
  `storage_class_table_matches_variants` fails on drift.
- **New ABI-pinned type**: record the contract in the ABI/representation tier and
  expose access through `::`, never through arithmetic.

**2026-12-18 amendment.** The immutable bound-literal copy described above is
now actually emitted: `emit_let_statement` calls `briev_bits_to_str` for a
String-typed local initialised with a quoted literal, records `Malloc`, and
the HIR owned-storage pass marks that binding fresh so its release is emitted
at scope exit. A bare literal expression remains static. A local that is
reassigned anywhere keeps its static literal initializer so conditional/loop
path ownership does not promise an unconditional release. This also removes
the former accidental dependence on a stale `alloc_strategies` entry surviving
across function boundaries.

## Literal collections at evaluation boundaries

The first element supplies an inferred list type. It cannot prove that
every row fits. For a literal foreach source or method argument, the
checker walks the entire tree against that inferred type. For generic
calls it checks against the substituted list parameter. An empty row
has no leaves to check. A compatible collection variable can supply a
row directly. Collection construction alone cannot prove its contents.

The checker identifies the list constructor from the inferred literal.
Other collection constructors keep their own rules, including the meaning
of each generic argument. The outer typed block keeps construction at
the original evaluation site. Remove that bridge once typed HIR supplies
the same information through lowering. See the [2026-12-31 regression
plan](../plans/2026-12-31-083958-recursive-list-validation.md).

### Empty method arguments and HIR

A declared object method can supply the missing element type when the
first-element chain ends at an empty list. Checking and elaboration use the
same receiver offset and generic substitution. Subsequent rows are checked
against the resulting element type. A nonempty inference seed retains
the existing method compatibility check.

For a single local or global binding the declared construction type belongs
to the list initializer in typed HIR. Reannotation recomputes it and the
typed verifier checks agreement. Destructuring does not assign one slot's
type to an entire aggregate. This fact conveys no storage or layout promise.
