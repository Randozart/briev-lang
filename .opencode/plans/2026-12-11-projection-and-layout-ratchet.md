# `StringData#` projection and the layout-arithmetic ratchet

**Date:** 2026-12-11
**Predecessors:** `2026-12-10-type-facts-storage-class.md` Stage 4,
`2026-12-11-type-facts-next-leg.md` Step 5.
**Status:** the intrinsic is LANDED; the stdlib migration and the ratchet remain.

**Landed (2026-12-11).** `StringData#(s) -> Ptr<Bit<8>>` is wired end to end:
signature + both name lists (`intrinsic_signatures.rs`), the backend emitter
(`emit_string_data`, a `getelementptr` past the `[len: i64]` header),
the normalizer's supported-set, the interpreter arm, and SPEC §15.2. The
interpreter's heap-backed String has the SAME `[len][bytes]` layout, so the arm
is `addr + 8` and the two lanes agree by construction; a host-bytes value is
**refused** rather than given an address that aliases nothing.

**Gate, and its disproof.** `tests/projections.rs::string_data_matches_the_header_arithmetic`
runs two programs — one through the projection, one through `(s as Data) as Int + 8`
— and asserts identical stdout (65, the first byte of "AB", so the comparison
cannot pass on two empty outputs). Forcing the emitter's offset to 0 fails it with
"the projection must address the same byte as the header arithmetic".

**Migration landed (2026-12-11) — and the metric was wrong.**

Classifying the 52 `as Data` sites split them three ways: **9 data-pointer** sites
(`(s as Data) as Int + 8`), **2 header reads** (`Load#((s as Data) as Int, 8)`, which
*is* `::Bytes`), and **41 protocol casts** (`(buf as Data) as String`, `(flag as
Data) as Int`) that are not layout arithmetic at all. So the census metric defined
in §1 over-counted by 4×: the honest unit is **layout arithmetic**, and its
baseline was 11, not 52. The plan's own number is corrected here rather than
carried forward.

All 11 are migrated: the 9 data-pointer sites to `StringData#`, the 2 header reads
to `s::Bytes`. **One site remains**, and it is the ABI exemption this file
predicted: `lib/glue/c/types.bv:56` (`((handle as Data) as Int) + 8`) is the
foreign boundary, which is legitimately layout-aware.

**The migration needed a fourth wiring site, found by measuring IR, not by
reading code.** `StringData#` returned a raw `ptr`, but the backend stores a
`Ptr<T>` in an **i64 register** by convention (`emit_cast` treats `Ptr → Int` as
an identity for that reason). The result was `add i64 %ptr, …` — invalid IR,
caught by the verifier. `emit_string_data` now `ptrtoint`s after the GEP.

**And a fifth: the reclamation walkers.** Left unclassified, the fallback treats
the intrinsic's result as an *allocation*, and every callable inlining it gains a
region frame — measured at **539 added `region.frame` lines** across the 21 IR
pins. Both lanes now model it as `Constraint::Copy(base, result)`: an interior
pointer into the receiver's storage, a view, never a fresh allocation. With that
arm the migration's frame delta is exactly **0**.

**Evidence.** 74/74 across `ir_skeleton`, `projections`,
`interpreter_corpus_parity`, `escape_free_ownership`, `memory_campaign` and
`daily_use_smoke` (the last compiles, links and runs the whole tier1 corpus —
1317 s). The pin churn is register renumbering plus `byte_raw`'s shape
(`gep i8 +8; ptrtoint` instead of `add 0, 8; add; inttoptr`); no new `alloca`
appears in any pin.

**The recursive census found eleven more sites, and the ratchet is landed.**

The hand greps behind the earlier counts only ever read `lib/std/*.bv`. The
recursive walk in the new gate reads `lib/std/**` and `lib/glue/**`, and it
immediately reported **11 further sites** in `ai/`, `db/`, `image/`, `net/` and
`os/` — the same two shapes, each verified to be a `String` before migrating.
That is the census tool correcting the operator on its first run, which is the
argument for building the measuring instrument before trusting the number (the
same lesson the ownership switch learned).

All 11 are migrated, so the net count is now **0** and the ceiling is 0, with the
foreign C ABI as the single exemption.

`tests/layout_arithmetic_census.rs` (registered per commit) enforces four
properties, each with its disproof:

| Property | Disproof run |
|---|---|
| count ≤ ceiling | injected `((s as Data) as Int) + 8` into `string.bv` → fails naming the file and line |
| ceiling not stale (count < ceiling fails) | lowering a ceiling without a gain leaves the test red until re-baselined |
| corpus floor (≥ 40 files read) | the floor is in the test; an empty walk fails it |
| every exemption is real (file exists AND carries sites) | removing a site from `lib/glue/c/types.bv` fails the exemption audit |

`daily_use_smoke`'s tier1 corpus (1317 s) and the conformance sweep (356 s) both
run over the migrated tree; the census is the only test whose `--nocapture` output
is designed to be read by an operator.

**Still not done:** nothing in this plan. Stack B's `#229`/`#230` each add a site,
so that PR must raise `total_ceiling` to 2 in the same reviewed edit — the stale
check makes that unavoidable rather than optional. With the corrected metric its ceiling is 1
(a single documented exemption), but `#229`/`#230` each add a layout site, so the
number must be set after they land — exactly as Stage 4 requires.

---

## 1. The census, measured (2026-12-11)

The recorded "51 sites" was never given a definition, so it could not be
re-measured — the first thing this leg did was find one. The operational metric is:

> **`as Data` occurrences in `lib/std/**` and `lib/glue/**`** — each one is a place
> a Briev program had to drop to the raw floor to know layout.

```
grep -rh "as Data" lib/std/*.bv lib/glue/**/*.bv | wc -l   # => 52
```

| File | Sites |
|---|---|
| `lib/std/cast_lanes.bv` | 15 |
| `lib/std/cast_portable.bv` | 11 |
| `lib/std/constants.bv` | 6 |
| `lib/std/string.bv` | 4 |
| `lib/std/cli.bv` | 4 |
| `lib/std/string_c.bv` | 2 |
| `lib/std/string_builder.bv` | 2 |
| `lib/std/float_fmt.bv` | 2 |
| `lib/std/env.bv` | 2 |
| `lib/glue/c/types.bv` | 2 |
| `lib/std/json.bv`, `lib/std/byte_at.bv` | 1 each |
| **Total** | **52** |

Two narrower metrics were tried and rejected as too narrow to be the ratchet:
`(x as Data) as Int + <offset>` yields 5, and `+ (8|16|24|32)` yields 130 (it
counts struct-field arithmetic that is not layout-*knowing*). The `as Data`
metric is the one that means "this program stopped using type facts".

## 2. Why the ceiling is not set yet

Stage 4 of the storage-class plan is explicit: **the ceiling is measured after the
PR queue lands**, because `#229` (`(text as Data) as Int + 8`) and `#230`
(`(body as Data) as Int + 8`) each add sites. Setting a "may only decrease"
ceiling at 52 today would force an exemption for every incoming PR — the ratchet
would describe a tree that no longer exists.

So this leg does the **projection first** (which decreases the count) and leaves
the ratchet to the leg that follows the stack merge. That ordering is also what
makes the ratchet meaningful: a ceiling set before any reduction just freezes the
status quo.

## 3. `StringData#` — the projection

Today a program asks for a String's bytes with
`Load#((s as Data) as Int + 8, 1)` — a cast to the raw floor, an integer add, and a
load. The compiler knows that offset; the program should not.

```briev
StringData#(s: String) -> Ptr<Bit<8>>   // the data region; the compiler knows +8
```

**No such projection exists today** (checked 2026-12-11): the reflection property
`::Bytes` on a String *loads the length prefix* (`emit_expr.rs:7246`), it does not
return the data pointer. So the `+ 8` arithmetic in `lib/std` has no typed
alternative — this intrinsic is the missing surface, not a rename of an existing
one.

- Register the intrinsic (signature table, backend, interpreter). Touch points to
  wire in one commit: `intrinsic_signatures.rs` (signature + the name list),
  backend emission beside `::Bytes` (so the header layout stays in one file),
  the interpreter arm, the typechecker's intrinsic inference, `spec/SPEC.md`
  §15.2, and the fixture that proves the projection equals the arithmetic.
- Emit `base + header offset` where the layout is already known — the same place
  `::Bytes` reads the header (`emit_expr.rs:7245`), so the knowledge stays in one
  file.
- Migrate only the sites that wanted the *data pointer*; a site that genuinely
  reasons about a second field stays as it is.
- The `Ptr<Bit<8>>` return is deliberate: pointer-typed results go through
  `ReturnKind::Exact`, so the projection is cheap. A struct-valued `ByteBuf` view is
  a separate question, to be evaluated only after this lands.

## 4. Invariants

1. **`StringData#` is equivalent to the arithmetic it replaces.** For every
   migrated site the emitted IR addresses the same byte. →
   `string_data_matches_the_header_arithmetic` (compare against a program that
   does the `as Data + 8` form; the linked binary's output must be identical).
2. **The projection is not a second layout knowledge site outside the allowlist.**
   The ratchet's allowlist names the intrinsic's implementation file. →
   `layout_arithmetic_census_below_ceiling` (Stage 4, after the queue)
3. **The count decreases and cannot rise back.** The migration removes sites from
   the census; the ratchet's stale check (count < ceiling ⇒ fail until the ceiling
   is lowered) keeps the gain. → `layout_arithmetic_census_below_ceiling`
4. **The intrinsic is observable where it must be.** A program that reads a
   String's bytes through the projection is live and prints the same output as
   before. → `string_data_projection_preserves_output`
5. **Instruction semantics do not drift between the interpreter and codegen.**
   → `interpreter_and_backend_agree_on_string_data` (the interpreter arm returns
   the same pointer arithmetic the backend emits)

## 5. Verification

Per commit: the intrinsic's unit tests, `interpreter_corpus_parity`, the tier1
goldens that touch strings, `ir_skeleton` (19 pins — a migrated site changes IR
only inside `lib/std`, which the pins do not compile, but the goldens do),
`ownership_gap_corpus`, `memory_campaign`. `bash scripts/gate.sh quick
--timeout-seconds 3200` before landing. `rustfmt --edition 2024 --check`;
`praetor validate --warn --target` on each changed directory.

**Every gate above lands with its disproof** (AGENTS.md Golden Rule 27). For the
census metric the disproof is explicit and cheap: add one `as Data` line to a
`lib/std` file and watch the count rise above the ceiling.

## 6. Risks

| Risk | Mitigation |
|---|---|
| A migration site needs a *different* field, not the data pointer | migrate only data-pointer sites; the classification is recorded per site before editing |
| The census metric is wrong for the ratchet's purpose | it is defined here, re-measurable by one command, and the tests pin the number |
| Setting a ceiling too early freezes the queue's additions | §2: the ceiling is set after Stack B lands |
| Interpreter/backend drift | invariant 5, plus `interpreter_corpus_parity` |
| A "reduction" that just moves the arithmetic | the metric counts `as Data`, so moving an offset into another helper does not reduce it |

## 7. Out of scope

Borrowed views (Wave 2) — a language feature with its own retirement gate;
`String`-as-`coll`; per-coll destroy ops.
