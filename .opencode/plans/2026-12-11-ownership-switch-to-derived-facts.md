# Ownership from derived facts — the Stage 3 switch

**Date:** 2026-12-11
**Parent:** `.opencode/plans/2026-12-10-type-facts-storage-class.md` Stage 3.
**Prerequisites landed:** `owned_kind` (`7b69120dc`), `HirShapes` (`37c7596de`),
the `kind_of` totality decision (`2256e4043`).
**Status:** LANDED 2026-12-11 — `26ad1933c` (Stage 0), `127ad506d` (the switch),
`47d49dd13` (rename + gates), `c7abd2cdf` (invariants 4 and 9). Invariants 1–4,
6–9 have their tests. Only invariant 5's **corpus clause** remains: the skip-not-
guess policy and the `GapNoKind` event are in place, but nothing yet sweeps the
corpus asserting the gap count is zero.

**Result.** 19/19 `.ir.skeleton` pins byte-identical through the full pipeline —
which also answered the open question whether `HirShapes` sees the stdlib coll
(it does). 36/36 `owned_storage`, 47/47 with `coll_storage` + `type_shapes`,
15/15 across `memory_campaign`, `escape_free_ownership`, `publish_reclamation`
and `load_prerequisites`.

**Two real differences the tests caught during the switch** (both kept in the
code with their reasoning):

1. Replacing `is_list` with "owns storage" in the argument-temp hoister let
   **String** temporaries be hoisted, which makes the argument adapter emit
   `inttoptr` on an already-pointer register — invalid IR. That gate is coll-only
   again (`kind_of == Some(Coll)`): still derived, still narrower than ownership.
2. Five lib fixtures used `List<T>` without declaring it. Ownership is derived
   from the declaration, so `annotated()` now prepends the collections
   declarations the real pipeline receives from the stdlib. The pins confirm the
   real pipeline was never affected — the fixtures were.

**Invariant 5's corpus clause landed** (`tests/ownership_gap_corpus.rs`): the
whole corpus — 187 programs across `tests/tier1` and `tests/fixtures/load` — is
swept through `brievc memcheck` in `gate.sh full`, asserting zero gaps. Two floors
keep it honest: a file floor (≥150) so a sweep that finds nothing fails, and a
**release floor** (≥20 releases observed) so "zero gaps" cannot be true merely
because the census saw no release work. Proven discriminating: with the derivation
forced to fail the sweep fails in 7 s; restored, it passes in 5.7 s.

**Invariant 5 landed too** (`skipped_gap` at every derived-kind site, a gap line in
`brievc memcheck`, and a per-commit sweep over the pinned + user-coll fixtures with
a floor of 10 programs). Full library suite 4209/4209 after the switch.

**The census alone was not enough — and the experiment proved it.** Forcing the
derivation to fail (`kind_of -> None`) and re-running memcheck reported
`releases inserted: 0, ownership gaps: 0` on a fixture that had emitted one
release. The release never happened and *nothing recorded why*: the kind flows
through the `owned` map, so a gap there was silent, and only the two direct
release sites reported. That is the project's own failure mode — a gate that
reports success by inspecting nothing.

Fixed by (a) calling `skipped_gap` at every site that derives a kind, including
the map inserts, and (b) a `debug_assert` in `kind_of` that an owned type always
has a releaser, which the forced failure hit instantly with
`an owned type must have a release kind: Applied("SampleSeries", ...)`. The
assertion is the real tripwire in test builds; the census is the safety net for
release builds, where assertions are off.

---

## 1. Why this exists

`src/hir/owned_storage.rs` decides which values get a compiler-inserted release,
which tail-loop parameters are fixed by loop lowering, and which returns are
fresh. It answers "does this own storage" by matching type NAMES:

```rust
fn is_string(ty: &Type) -> bool { matches!(ty, Type::Custom(n) if n == "String") }
fn is_list(ty: &Type)   -> bool { matches!(ty, Type::Generic(n, _) | Type::Applied(n, _)
                                            if n == "List") }
```

`analysis::coll_storage` already owns the derived answer (`owns_heap_storage`,
`owned_kind`), and `hir::type_shapes::HirShapes` now supplies the declared shapes
it needs. This plan removes the guesses.

**The switch is not a rename; it changes what the compiler knows.** Today a
user-declared `coll obj Queue<T>` is *not* owned, so no release is inserted and
it leaks. Derived, it is owned from the day it is declared — the author writes a
composite and ownership works with zero compiler changes (Golden Rule 24's test).

---

## 2. Research findings (2026-12-11, repo evidence)

| # | Finding | Consequence for the plan |
|---|---|---|
| F1 | Both context structs are built once, inside `insert_releases_with_report(program, …)` (`TailFactCtx` :338, `Pass` :379) | `HirShapes::from_program(program)` is a one-line addition |
| F2 | `is_string` answers **two different questions**: ownership (`owned_ty`) and "is this cast target the String ABI" (`:1723`, `:1772`) | those two sites must NOT switch to `owns_heap_storage`; they take a `primordial_ownership`-based predicate |
| F3 | `is_fresh`/`is_fresh_rhs` already take 6 parameters and have 17 call sites | the switch needs a `FreshCtx` bundle — a net reduction in parameters |
| F4 | `StorageKind::List` emits `call @coll_destroy(handle)`, and `coll_destroy` (`lib/std/cast_lanes.bv:1249`) reads the handle generically (data at offset 8, arena-checks both block and object) | broadening `Owned` to any heap-stored coll is sound: the releaser is type-agnostic |
| F5 | **No `Destroy` op exists** anywhere in the compiler or stdlib | the soundness premise holds today, but it is a property of the scaffold, not a law of the language — it must be stated and gated (§3) |
| F6 | The backend's tail-loop gate (`emit_toplevel.rs:1514`) is LLVM-type based (`i64\|i32\|i16\|i8\|i1\|ptr` or boxed), not name based | an owned coll handle (a pointer) is already accepted there; the frontend approximation agrees once derived |
| F7 | One pinned fixture (`match_arm_binding_leak`) exercises `List` | the 19 pins have teeth on the change; a disagreement on List's shape moves a pin immediately |
| F8 | `HirShapes` must see the stdlib's `coll obj List<T>` in `type_defs`; if it does not, every List silently stops being owned | Stage 0 proves this BEFORE any site is touched |
| F9 | A refinement alias (`type Ints: List<Int>`) is not `is_coll` | known gap, recorded in §7; `HirTypeDef.parent` is the resolution path |

---

## 3. Decisions

1. **Derive, and treat every heap-stored coll as first-class.** `Owned` is a
   property of the declaration, never of a name list. A user coll needs no
   compiler change to be released correctly.
2. **State the safety premise and gate it:** *`Owned` ⇒ the value's ABI is one
   handle slot, released by the coll scaffold's single releaser.* When per-coll
   destroy ops arrive, the test fails **before** the compiler can call the wrong
   releaser.
3. **Measure equivalence, do not declare it.** Stage 0 classifies each input as
   `equivalent` (String, `List<T>` in all three spellings) or `widening` (user
   coll: legacy `false` → derived `true`); anything unclassified is a failure,
   and there is a **non-zero floor on widening cases** so the test proves
   generality rather than merely passing. Behavioural equivalence is carried by
   the 19 `.ir.skeleton` pins, which is evidence; the table pins the semantics.
4. **A classifier gap is a leak, never a wrong free — and it is counted.**
   `release` takes `Option<OwnedKind>`; `None` emits nothing *and* records an
   event, so a gap is visible in the census instead of silent.
5. **Name the concept.** `OwnedKind::Lst` → `OwnedKind::Coll`,
   `StorageKind::List` → `StorageKind::Coll`. A pass that says "List" while
   deriving "coll" teaches the next reader the wrong concept.

---

## 4. Stages

### Stage 0 — pre-flight (additive; no call site touched)

- `src/analysis/coll_storage.rs`: a declared classification table over
  hand-built shapes — String, `List<T>` (`Generic`/`Applied`/`Custom`),
  a user growable coll, an inline coll, an undeclared name, a scalar.
- ~~A test proving `HirShapes` sees the stdlib declaration~~ **Deviation
  (2026-12-11):** a lib test cannot resolve stdlib imports (no public
  resolve-to-items helper exists), so the test indexes a **mirror** of the
  stdlib declarations (`struct ListBuffer<T> { data: Ptr<T>; }; coll obj
  List<T> { inner: ListBuffer<T>; };`). F8 is detected instead by invariant 3:
  if `HirShapes` failed to see the stdlib `List`, every List would derive
  `Unknown`, no release would be inserted, and `match_arm_binding_leak` (F7)
  would move immediately. The mirror test proves the *indexing*; the pins prove
  the *visibility*.

**Gate:** the classification test passes with `equivalent` for String/List and
exactly one `widening` row. **Result 2026-12-11:** 36/36 `owned_storage` tests,
including a `List` in both `Generic` and `Applied` spellings agreeing with the
name test, and `Queue` owning where the name test says no.

### Stage 1 — plumbing only (no semantic change)

- `Pass.shapes` and `TailFactCtx.shapes`.
- A read-only `FreshCtx` bundle replacing `is_fresh`'s six loose parameters
  (also absorbing what `collect_fresh` already threads).
- Helpers still name-matching.

**Gate:** zero behaviour change — 19 pins byte-identical, lib suite green.

### Stage 2 — switch, split, rename, and count gaps

- Ownership sites (`owned_ty`, `returns_owned`, `kind_of`) → `owns_heap_storage`
  / `owned_kind`; delete `is_string`/`is_list`/`owned_ty`/`kind_of`.
- The two cast sites → a String-ABI predicate derived from
  `primordial_ownership` (F2).
- `release` takes `Option<OwnedKind>`; `None` emits nothing and records a gap.
- `OwnedKind::Lst` → `Coll`, `StorageKind::List` → `Coll`.

**Gate:** all invariants below; the 19 pins are the stop signal — any movement
means the derivation disagrees somewhere and the switch stops.

---

## Invariants

1. **Ownership is derived, never enumerated.** No `n == "String"` /
   `n == "List"` remains in `src/hir/`; the primordial table is the only place a
   type name decides ownership. → `no_name_based_ownership_checks` (positive
   floor: finds the predicate call, finds zero literal comparisons).
2. **The String-ABI question never answers for a coll.** A `List` cast is not a
   String cast. → `string_abi_predicate_is_not_coll_ownership`.
3. **The switch changes no emission on the pinned corpus.** → 
   `ownership_switch_is_ir_identical` (19 `.ir.skeleton` pins), tier1 goldens,
   `memory_campaign`, reclamation suites.
4. **`Owned` implies one handle slot**, so release and tail-loop lowering agree
   with the backend's LLVM-type gate (F6). →
   `owned_storage_is_one_handle_slot`.
5. **A classifier gap never frees, and is counted.** → 
   `release_gaps_emit_nothing_and_are_counted`, plus a corpus assertion that the
   gap count is zero (a gate that reports success by inspecting nothing is
   worse than no gate).
6. **`Inline` / `Unknown` stay unreleased** — unchanged conservative direction.
   → `inline_and_unknown_still_unreleased`.
7. **The derivation agrees with the legacy predicates on String and List in
   every spelling**, and disagrees only where the table declares widening. →
   `hir_shapes_agrees_with_legacy_for_string_and_list`.
8. **The widening is general, not accidental.** At least one declared
   `widening` row, and a user coll is owned though the legacy predicate says no.
   → `a_user_coll_is_owned_though_the_legacy_predicate_says_no` (floor ≥ 1).
9. **The scaffold releaser contract holds** for every growable coll in the
   registry — and fails first if a per-coll destroy op is ever introduced. →
   `every_growable_coll_releases_through_the_scaffold`.

## Named tests

| Stage | Test | Proves |
|---|---|---|
| 0 | `hir_shapes_agrees_with_legacy_for_string_and_list` | invariant 7 |
| 0 | `a_user_coll_is_owned_though_the_legacy_predicate_says_no` | invariant 8 |
| 0 | `hir_shapes_sees_the_stdlib_coll_declaration` | F8 / invariant 7 |
| 0 | `inline_and_unknown_still_unreleased` | invariant 6 |
| 2 | `ownership_switch_is_ir_identical` | invariant 3 |
| 2 | `no_name_based_ownership_checks` | invariant 1 |
| 2 | `string_abi_predicate_is_not_coll_ownership` | invariant 2 |
| 2 | `owned_storage_is_one_handle_slot` | invariant 4 |
| 2 | `release_gaps_emit_nothing_and_are_counted` | invariant 5 |
| 2 | `every_growable_coll_releases_through_the_scaffold` | invariant 9 |

## 5. Verification

`bash scripts/gate.sh quick --timeout-seconds 3200` per stage, plus the
conformance complement for code changes; `praetor validate --warn --target` on
each changed directory (changed-file baseline, not a clean tree); `rustfmt
--edition 2024 --check`. Config/behaviour changes get their own gate, never a
tail-end append. Commit per stage and land with `git fetch` +
`git push origin HEAD:main`.

## 6. Documentation to update

- `spec/SPEC.md` §8.10 (ownership derivation, first-class user colls, the
  single-releaser premise) and §14.3 (the declared-fact paragraph's scope).
- `docs/architecture/type-facts.md` — the switch replaces the name tests.
- `BUGS.md` — the refinement-alias gap (§7) as a recorded limitation, not a bug
  discovered later.
- Parent plan Stage 3 marked superseded-by-this-plan.

## 7. Out of scope (recorded, not forgotten)

- **Refinement aliases** (`type Ints: List<Int>`): **CLOSED as unreachable**
  (2026-12-11). A probe proved a coll cannot be a refinement parent (not even one
  declared in the same file) and a coll literal never has the refinement's type.
  Pinned by `a_coll_refinement_cannot_be_declared`; see
  `2026-12-11-hygiene-alias-and-named-sendto.md` item A. `HirTypeDef.parent`
  remains the path if the language ever permits it.
- `analysis/defn_liveness.rs:924` and the two `enum_repr` sites: they ask about
  **payload** shape, not storage shape — a different question, its own leg.
- Per-coll destroy ops: do not exist (F5). When they do, invariant 9 fails first
  and the derivation must carry the releaser name instead of a kind.

## 8. Risks

| Risk | Mitigation |
|---|---|
| `HirShapes` does not see stdlib colls (F8) → every List unowned | Stage 0 proves visibility before any site moves |
| Conversion of `is_string`'s two questions into one | invariants 1 and 2 pull in opposite directions on purpose; the tests separate them |
| Pins move on a legitimate improvement | the switch stops; investigate, then decide whether the pin or the derivation is wrong — never edit the pin to fit |
| `FreshCtx` churn hides a behaviour change | Stage 1 is plumbing only, gated on zero pin movement before any semantics change |
| A gap is "fixed" by defaulting to a kind | forbidden: `None` never frees; a gap is a `coll_storage` bug with a file:line, not a guess |
