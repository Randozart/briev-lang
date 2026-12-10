# W3′ — The escape hatch must not contradict a derived fact

**Date:** 2026-12-10
**Supersedes:** `2026-12-09-hardware-closure-and-allocation.md` §3 W3 (allocation-lifting pass),
which is preserved there as *specified but unbuilt* with its retirement conditions.
**Trigger:** `lib/std/ai/openvino.bv:94` returns a `String` whose header it frees one line
earlier. Investigating why nothing caught it exposed a rule the language already
states and does not enforce.

## The principle

> **The escape hatch is trusted only where it cannot contradict a derived fact.**

`Free#` is the disclosed escape from the ownership scheduler (Rule 3: special
treatment is fine, hiding it is not). But the compiler already derives
"this allocation escapes" — `src/analysis/allocation.rs:403`
(`summarize_escapes`) and its dataflow DAG (`DagNode::Return`, `DagNode::StateWrite`,
`:453-456`). When the program then frees that same allocation, the hatch is
contradicting a fact the compiler proved. That is not a preference; it is a
use-after-free. The taxonomy's error arm applies (keyword-taxonomy.md §5).

This is Golden Rule 25's shape a second time: *a discharged fact is an
optimization input* — and, symmetrically, a derived fact must be consumed as a
**veto**, never quietly discarded.

## Why not the lifting pass

Three independent reasons, recorded so the idea is not lost:

1. **Nothing to lift on the allocation axis.** `Alloc#(size)` (one argument) *is*
   "compiler picks" (`src/backend/llvm/intrinsics.rs:1499`: scope-based default; the
   other five forms are explicit dispatch). Typed declarations already allocate via
   entry-block allocas.
2. **The nominated exemplar is outside the pass's class.** A lift must prove the
   buffer does not escape; in `cstr_to_string` the buffer *is* the returned value.
   The pass would correctly refuse the very case it was proposed for.
3. **Doctrine.** Recognizing `Alloc#` + `Store#` is shape-matching (Rule 23), with no
   proof obligation and no metric (Rule 20).

**Retirement conditions for the pass** (when it would become justified): a consumer
whose buffer provably does not escape, *and* a named metric the lift improves
(allocation count, arena eligibility, IR size). Absent both, it is unbuilt.

## Research findings (cited)

- Escape facts exist twice and are not consumed as a veto:
  `src/analysis/allocation.rs:403` (`summarize_escapes`) and the DAG's
  `Return { var }` / `StateWrite { var }` (`:453-456`), plus
  `src/hir/owned_storage.rs:9` ("not returned by name, nor passed to an
  escaping/consuming parameter").
- `Free#` is already *recognised* by the allocation analysis as a borrowed consumer
  (`allocation.rs:50,111,318,667`) — so the pair (escapes, freed) is known and never
  compared.
- The layout recipe `[len][bytes][NUL]` appears **17×** in `lib/`; 100 `Free#(` sites
  exist in `lib/`. Hence the staged rollout below.
- `src/hir/owned_storage.rs:506-516` (`is_string`/`is_list`) does type-name matching,
  against Rule 19. Pre-existing and **out of scope**; logged in `BUGS.md`.

## Invariants

1. Freeing an allocation that escapes by being **returned** is a compile error, and
   the diagnostic names the value and the escape.
   → `free_of_returned_local_is_an_error`
2. Same for escape by **state-field write** and by **retaining call parameter**.
   → `free_of_state_stored_local_is_an_error`,
   `free_of_local_passed_to_retaining_param_is_an_error`
3. Freeing a **non-escaping** allocation still compiles, and its IR still contains the
   free (no over-reach: the canonical pattern must survive).
   → `free_of_non_escaping_local_is_accepted`
4. The rule's source is the derived escape facts, not a heuristic the diagnostic
   invents: the three cases above must report *different* escape kinds.
   → assertions inside the three fixtures (each asserts its own reason string)
5. The adoption recipe has exactly one definition in `lib/`, and the census can only
   fall. → `adoption_recipe_census_ratchet` (17 → 16 after the fix; floor enforced)
6. A `String` produced by the adoption path and one produced by the compiler's
   construction path are interchangeable: equal `Length`, equal bytes, `str_to_c`
   returns `handle + 8`, terminal NUL present.
   → `adopted_and_constructed_strings_are_interchangeable`
7. The flip from report to error is evidence-based: before the arm was enabled, the
   report found the known site (`openvino.bv`), so the gate is not passing by
   inspecting nothing. → `escape_free_report_finds_the_known_site` (floor ≥ 1 before
   the fix; the fixture is re-pinned after it)
8. Every changed file is gated per commit: the new test suite is listed in
   `scripts/gate_selection.py::QUICK_INTEGRATIONS`, so `gate.sh quick` runs it.

## Stages

- **A — detector in report mode.** `src/analysis/allocation.rs`: expose
  `free_of_escaping_allocs(items) -> Vec<FreeOfEscape { name, escape: EscapeKind, site }>`
  built from the existing DAG + summaries. `EscapeKind` = `Returned` | `StateWrite` |
  `RetainingParam(name)`. Surface through `brievc memcheck` (report only).
- **B — census + triage.** Run over `lib/` + the corpus; classify every hit in this
  plan (real UAF / legitimate non-retaining / analysis imprecision). Refine the rule
  for false positives; fix true positives.
- **C — flip to error.** Lift into the backend's `errors()` path (the W2 pattern:
  `LlvmContext::errors()` → `compile.rs`). Compile-fail fixtures + the planted control.
- **D — one adoption definition.** Delete `cstr_to_string`; call `cstr_to_briev`.
  Census ratchet 17 → 16 with a floor.
- **E — docs.** SPEC (freeing an escaping value is an error), `keyword-taxonomy.md`
  §5.1 (the principle above), `BUGS.md` (the UAF; the `owned_storage` Rule 19 item),
  parent-plan W3 cross-reference.

## Named tests

| Test | Invariant |
|---|---|
| `free_of_returned_local_is_an_error` | 1, 4 |
| `free_of_state_stored_local_is_an_error` | 2, 4 |
| `free_of_local_passed_to_retaining_param_is_an_error` | 2, 4 |
| `free_of_non_escaping_local_is_accepted` | 3 |
| `adoption_recipe_census_ratchet` | 5 |
| `adopted_and_constructed_strings_are_interchangeable` | 6 |
| `escape_free_report_finds_the_known_site` | 7 |

## Execution record (2026-12-10)

**Stage A → B turned the rule into a local check.** The first implementation read
escape kinds off the allocation DAG. Calibrating it against `lib/std` produced
three false-positive classes in three iterations, and all three were
flow-insensitivity:

| class | example | resolution |
|---|---|---|
| callee that RETURNS its argument read as retaining it | `fill_neg`, `tty_ioctl` | `summarize_escapes` conflates "result aliases the arg" with "callee retains it" → a call is **not** a veto proof; dropped `RetainedByCall` (invariant 2's call arm deferred) |
| call result assumed to denote its argument | `int_to_str` frees a scratch buffer after `briev_bits_to_str` copies out | call-derived aliases are not followed |
| free in one branch paired with a term in another | `tty_snapshot` | the check is **per statement list**: free and escape must occur in the same list |

The final rule is a straight-line scan over each statement list (nested lists get
their own scope, with the enclosing aliases as a read-only seed). It is smaller
than the DAG version and sound by construction.

**Census.** 11 real sites in 5 files, every one `Free#` of the String header the
function was about to return: `openvino::cstr_to_string`, `cli::arg`,
`cast_lanes::{char_to_str, briev_str_substr, fresh_string, briev_getenv_briev_impl}`,
`cast_portable::{char_to_str, briev_str_substr, fresh_string}`,
`string_builder::builder_to_string`. The free WAS emitted: the IR ran
`__briev_region_adopt` then `__briev_region_free` on the header and only then
`__briev_region_transfer` + `ret`. `region_free` unhooks the buffer's record from
the active frame without poisoning anything (the region is one bump block), so the
returned handle points at a live byte range the allocator may reuse — which is why
an ASan A/B was silent. Under a Malloc strategy it is an outright use-after-free.
The regenerated `.ir.skeleton` pins show the removed `region_free` call, which is
the evidence that the defect was real and is gone.

**Stage C** — flipped to a compile error in `src/compile.rs` (before the strategy
pass, which owns the `Alloc#` stamps). **Stage D** — the eleven frees are gone;
the AI lane's duplicate of the adoption recipe now calls
`cast_lanes::cstr_to_string` (the canonical `glue/c/types.bv::cstr_to_briev` never
had the free, which is what made the copies wrong).

**Invariant 5 amended.** The recipe appears **17** times and cannot collapse to
one: `cast_lanes`/`cast_portable` are deliberate per-lane mirrors and several
callers (`os/dir`, `os/fs`) grow rather than adopt. The invariant is therefore a
census that may only fall (`adoption_recipe_census_ratchet`, ceiling 17, with a
non-zero floor so it cannot pass by inspecting nothing).

**Invariant 2 completed (2026-12-10, follow-up).** `StateWritten` landed first
(top-level `let` fields count as state). The retaining-parameter arm needed a
summary that `summarize_escapes` cannot supply, so a second, PROOF-BASED one was
added: `summarize_retains` marks a parameter only when its body proves it reaches
program state, or passes it to a callee already proven to retain. Unknown/foreign
callees prove nothing and therefore mark nothing — the polarity a veto requires.
`summarize_escapes` is untouched, so allocation-strategy selection is unchanged
bit for bit. Pinned by `free_of_local_passed_to_retaining_param_is_an_error` and
its counter-case `returning_callee_is_not_retention` (the exact false positive
that the conflated summary produced: `fill_neg`/`tty_ioctl` return or write into
their argument, and are correctly not retention). Census over `lib/` after the
change: still 0.

## Verification record

| Check | Result |
|---|---|
| `cargo test --test escape_free_ownership` (6 tests) | PASS |
| detector census over `lib/` after the fixes | 0 hits |
| ASan A/B of `fresh_string` with and without the `Free#` | identical, silent (free elided) |
| `gate.sh quick` (suite wired into `QUICK_INTEGRATIONS`) | see commit |

## Out of scope (stated, not hidden)

- The lifting pass (see retirement conditions above).
- The other 16 layout sites — census only, each may adopt/resize differently.
- `src/hir/owned_storage.rs` type-name matching (Rule 19) — its own `BUGS.md` item.
- Any new analysis. The detector consumes existing facts.

## Rollback

Each stage is a separate commit. Stage C is the only behaviour-changing one (it turns
a class of program from accepted to rejected); reverting it restores report mode
because the detector and the error lift are separate functions.
