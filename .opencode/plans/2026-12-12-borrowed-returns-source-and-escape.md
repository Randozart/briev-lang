# Borrowed returns: carry the source, then check the escape

**Date:** 2026-12-12
**Predecessors:** `2026-12-12-open-prs-and-wave2-research.md` (findings),
`2026-12-10-type-facts-storage-class.md` §14 (Wave 2 as originally scoped),
`2026-12-11-type-facts-next-leg.md` (the PR chain).
**Status:** CONFIRMED 2026-12-12. Owner's decisions, recorded here because they
settle §6 and the scope question:

1. **#235 lands first**, then the pins are re-refreshed against the merged tree.
2. **S3 (`borrowed<source>`) is deferred indefinitely.** Offset-views (#233) stay
   the blessed stdlib pattern for performance; the language feature is pursued for
   correctness and FFI, and only when S2's diagnostics show ambiguity is common
   enough to need naming.
3. S1 and S2 proceed as written; the escape check stays a census event (denied
   under `--deny-memory-ambiguity`), never a default compile error.

---

## 1. What the research changed about the shape

The storage-class plan framed Wave 2 as "the borrowed-views language feature".
The research says two of its four questions are already answered, and a third is
half-wired:

| Question | Today |
|---|---|
| Can a value *be* a view over another's bytes? | yes — zero-copy slices; #233's validated offsets |
| Does the runtime keep the owner alive? | yes — #235 (frame-chain owner preservation) |
| Does the pass refuse to release a borrowed result? | **yes, already** |
| Can the compiler say *which input* a result borrows, and reject one that outlives it? | **no** |

That third row is the surprise. `borrow_result_summaries`
(`src/hir/owned_storage.rs:974`) already derives the set of callables whose every
return is a bare parameter identifier, and the pass **consumes** it: a call to
such a callee is recorded as an `Alias` and no release is inserted
(`src/hir/owned_storage.rs:2376-2390`). So the emission half of borrowed returns
exists and is derived — not annotated.

What is missing is the **source** (which parameter) and the **escape check** (does
the result outlive that parameter's storage). Everything else in §14.1 —
`consume`, `shared`, the FFI categories — is a different, larger question.

## 2. The gap, precisely

1. `borrow_result_summaries -> HashSet<String>`. A callee is in the set when *all*
   its returns are `Identifier`s naming *some* parameter. The mapping is therefore
   "borrows something", not "borrows parameter `i`".
2. No `Type::Borrowed` exists in the AST (checked: no `Borrowed` variant under
   `briev-verify/src/ast/`), so `borrowed<source>` needs parser + AST + typechecker
   before it can appear in a signature.
3. Nothing rejects a borrowed result that outlives its source. That is the one new
   *unsoundness-adjacent* shape this work would close — and the reason it is worth
   a leg at all, since #233 shows the memory win is available without it.

## 3. Stages

### S1 — carry the source (additive, behaviour-preserving)

Replace the set with a map that keeps the source:

```rust
enum BorrowSource {
    /// Every return names the SAME parameter: the borrow's source is known.
    Single(usize),
    /// Returns name different parameters on different paths. Still "a borrow"
    /// for the alias rule, but the caller cannot be told which input must
    /// outlive the result.
    AnyParam,
}
fn borrow_result_summaries(program: &HirProgram) -> HashMap<String, BorrowSource>;
```

The alias decision keeps reading `contains_key`, so **emission is unchanged**
(that is the gate). `AnyParam` is the honest answer for a multi-source body —
claiming a single source there would be the "guess with a nicer name" failure.

**Gate:** 21 `.ir.skeleton` pins byte-identical; `layout_arithmetic_census`
unchanged; the existing `owned_storage` suite green.

### S2 — the escape check — **RETIRED IN WRITING (2026-12-12), premise refuted**

Implemented as written (a `Single(i)` borrow whose source argument is a
temporary), tested, and the test failed with the answer in the message: the
binding came out as `Release { list: true }`, not `Borrow`.

Reading the code showed why, and that the code is right:

- `is_fresh` on a call whose callee is a **param-return** summary
  (`owned_storage.rs`, the `pr.get(callee)` arm) judges the call fresh when
  **every candidate argument is fresh**;
- a List literal *is* fresh (`HirExprKind::List(_) => true`);
- so `let v = tail([1, 2])` where `tail` hands its parameter back is a legitimate
  ownership **transfer**: `v` owns the literal's block, and releasing it at scope
  end frees it exactly once.

There is no escape. My detector would have reported correct programs — or, at
best, never fired on the shape I believed unsafe.

**What the real escape would need** is a lifetime argument, not a shape: the
source's storage being *released before the binding's last use* (source local
reassigned or scope-exited while the result lives). That is a dataflow question
over the same `owned` map, materially larger than S2 as planned, and it must not
be attempted as a heuristic — the refuted version is evidence for why.

**Disposition.** S1 stands (the source is now carried, ready for a consumer that
can use it). S2 is retired rather than deferred: the next attempt should start from
the *release-before-last-use* shape and prove the shape is reachable before writing
a detector for it.

### S2 (original specification, kept for the record)


When a call result from a `Single(i)` callee is bound in a way that outlives the
source argument's storage, record a `BorrowEscapes { source: String }` event:

- source argument is a **local** of this callable whose scope ends before a use of
  the binding (or before the binding is returned/stored), or
- source argument is a **temporary/constructor expression** with no binding at all
  (its storage is the statement, the binding is not).

Reported through the existing census (`brievc memcheck`), and — if
`--deny-memory-ambiguity` is still live in the CLI — promoted to an error there so
a project can make it a hard gate. Compile-error by default is *not* proposed: the
current derivation is heuristic (bare-identifier returns), and a heuristic must not
reject code. That is the same polarity rule the W3′ veto learned.

**Gate:** `borrowed_return_escaping_its_source_is_reported` (a program that binds
the result past the source's scope emits the event, naming the source) and
`borrowed_return_within_its_source_is_silent` (the safe shape emits nothing).
**Disproof:** delete the scope comparison and watch the first test go silent.

### S3 — the keyword, only where inference cannot decide

`borrowed<source>` for a signature where the body cannot decide — several candidate
inputs, or a `frgn` with no body at all. This needs parser + `Type` variant +
typechecker + emission, and it is **deferred**: the demand the PRs show is served
by S1/S2, and S3 is the piece that risks becoming mandatory-by-convention (Golden
Rule 2). It should be planned against whatever S2's diagnostics reveal about how
often ambiguity actually occurs.

## 4. Invariants

1. **The derivation never claims a source it cannot prove.** A body returning
   different parameters on different paths is `AnyParam`; the alias rule is
   unchanged. → `multi_source_borrow_is_any_param_not_single`
2. **A single-source borrow is never released.** → `borrowed_return_is_not_released`
   (force the summary empty → the release reappears)
3. **A result used past its source's storage is reported, with the source named.**
   → `borrowed_return_escaping_its_source_is_reported`
4. **The safe shape stays silent.** → `borrowed_return_within_its_source_is_silent`
5. **A foreign callee is never claimed as borrowed without a declaration.**
   → `foreign_call_without_declaration_stays_owned`
6. **Runtime and frontend agree**: a borrowed result keeps its ancestor's owner
   (#235's property). → the `returned_storage()` fixture from that PR
7. **No emission change for programs without borrowed returns.** → 21 pins

## 5. PR landing order (from the research note)

1. **#235 first.** It is CI-green and closes the Codebender crash. After it merges,
   **re-refresh the 21 pins against the merged tree** — its skeleton hunks predate
   yesterday's refreshes, and pins are compiler output, not authored text.
2. **#229 → #230 → {#233, #234}** in chain order. #230's merge raises
   `config/layout-arithmetic.toml` (currently 0) as part of the same reviewed
   change, because its byte-body path is exactly the counted shape.
3. **Every PR lands after a release rebuild** so `tests/ir_skeleton.rs`'s freshness
   guard passes rather than refusing.

## 6. Open question for the owner

#233 reaches ~99% of the memory win with validated offsets and no language
feature. So: is S1+S2 worth a leg for **correctness** (rejecting a borrow that
outlives its source) while offset-views remain the blessed stdlib pattern for
**performance**? If yes, S3 can wait indefinitely. If the answer is "the language
feature should replace offset-views", S3 must be planned now, because stdlib code
written against offsets would later need rewriting.

## 7. Verification

Per stage: the `owned_storage` suite, `escape_free_ownership`,
`ownership_gap_corpus`, `ir_skeleton` (with a fresh release binary),
`layout_arithmetic_census`, `daily_use_smoke`. `bash scripts/gate.sh quick
--timeout-seconds 3200` before landing. `praetor validate --warn --target` on each
changed directory; `rustfmt --edition 2024 --check`.

## 8. Risks

| Risk | Mitigation |
|---|---|
| The escape check rejects working code | it is a census event, not a compile error; a heuristic must not veto |
| `AnyParam` is confused with `Single` at a call site | one enum, one `contains_key` read; invariant 1 pins the distinction |
| S2's scope analysis is shallow (only locals) | stated as the limit; anything it cannot see stays silent (conservative in the safe direction) |
| Frontend and #235's runtime disagree about ownership | invariant 6 uses #235's own fixture, so the two are tested together |
| Pins churn on every borrowed-return change | re-refresh against a fresh release binary; never hand-edit pins |

## 9. Out of scope

`consume`, `owned`, `shared` and the FFI ownership categories (§14.1) — separate
questions with their own gates. The `StringData#` projection and the ratchet,
landed. Wave 2's interpreter story: the interpreter has no frame chain, so a
borrowed return there needs its own rule or an explicit refusal, as `StringData#`
does — deferred until S2 shows whether the interpreters diverge.
