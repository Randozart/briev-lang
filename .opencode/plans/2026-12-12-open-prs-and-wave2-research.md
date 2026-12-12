# Open PRs and Wave 2 (borrowed views) — research notes

**Date:** 2026-12-12
**Mode:** research. No code changed; this is a reading of the repo, the open PRs,
and the nearest precedents elsewhere.
**Question:** what is actually open, how does it interact with what landed
yesterday, and what would Wave 2 have to be to serve the demand the PRs reveal?

---

## 1. The open PRs

Five, all by `@odecode`, all from 2026-12-11/12.

| PR | Title | Size | State |
|---|---|---|---|
| #235 | Preserve the owner of borrowed return values | +78/−266 | CI: 3/3 success |
| #234 | Reclaim discarded JSON trees in write-only entry loops | — | not inspected |
| #233 | Add validated JSON field access by byte offset | +164/−0 | — |
| #230 | In-place string appends and borrowed HTTP request bodies | +85/−13 | — |
| #229 | Decode JSON strings iteratively and release temporary buffers | — | — |

(#234 and #229 were not read in depth; #229 is the head of the chain #229 → #230
→ {#233, #234} already recorded in
`.opencode/plans/2026-12-11-type-facts-next-leg.md`.)

### 1.1 #235 is the runtime half of borrowed returns

The diff (`src/backend/llvm/reclamation.ll`, `__briev_region_transfer`) is small
and the idea is exact: the transfer routine used to scan the **whole active frame
chain** and re-link the returned pointer's allocation record to the caller's
frame. It now scans **only the returning frame's records**.

- a pointer whose record lives in the current frame → moved to the caller (a
  genuine ownership transfer);
- a pointer whose record lives in an **ancestor** frame → untouched, so it keeps
  its original owner.

That is a borrowed return implemented at the runtime level: *"a borrowed result
keeps its original owner; a locally owned result still moves to the caller."*
The new `returned_storage()` fixture in `tests/fixtures/load/reclamation_runtime.c`
pins both halves with an allocation count at each frame exit.

**This matters for Wave 2 because it settles the runtime question without a
type system.** Briev can already *execute* a borrowed return correctly; what it
cannot do is *say* that a return is borrowed, so the frontend assumes ownership
and either copies (stdlib) or frees too early (the Codebender crash this fixes).

### 1.2 #233 is a view design that needs no borrow types

`validated JSON field access by byte offset`: validate the document once with the
existing parser, then borrow `(offset, length)` pairs out of the caller's buffer;
decode strings/numbers on demand. Duplicate keys select the first, escaped keys
resolve, ranges are half-open, and a framed validator isolates boundaries that
would otherwise extend a number.

Measured downstream: 500 tool-call streams went from **2,210,739 bytes lost to
178,880** with the reader in place.

That is a *view* built out of `Int` offsets in an opt-in stdlib module — no
language change, no lifetime syntax. It is the strongest available evidence about
what Wave 2 is actually competing with.

### 1.3 #230 shows the same pattern for writes

`append_str_in_place` / `append_bytes_in_place` walk the builder descriptor
through growth instead of returning a new value; `http_request_bytes` copies a
borrowed body into the outgoing packet and uses its byte length for
Content-Length. Losses went **113.18 MiB → 9.51 MiB**.

It is also the PR that will trip the new ratchet: adding a byte-body path is
exactly the `(body as Data) as Int + 8` shape, so `config/layout-arithmetic.toml`
must be raised from 0 in that merge — a reviewed edit, as the file says.

### 1.4 Three merge hazards, in order of severity

1. **IR skeletons.** #235 regenerates all 21 `.ir.skeleton` files from a base
   older than yesterday's work; I regenerated the same 21 twice (ownership-switch
   era, then the `StringData#` alias arm). Its skeleton hunks will conflict, and
   its pinned content is stale relative to HEAD. Whoever lands #235 must
   **re-refresh against main after the merge**, not resolve the hunks by hand —
   the pins are compiler output, not authored text.
2. **The ratchet ceiling.** #230 (and #229) add layout sites. Ceiling 0 → the
   merged tree must raise it, or the census fails the merge.
3. **The stale binary.** Every PR was validated against *its own* built
   `target/release/brievc`. That is now the right discipline by accident; with the
   guard in `tests/ir_skeleton.rs` it is enforced — a stale binary makes the sweep
   refuse rather than vouch.

---

## 2. Wave 2: what exists, what does not

### 2.1 The language today

`spec/SPEC.md` §14.1 defines the algebra — `borrow`, `consume`, `owned`,
`borrowed<source>`, `shared` — and then states its own status
(`spec/SPEC.md:3620-3632`):

> These annotations are **specified, not yet implemented**: there is no parser or
> AST support for `borrow`, `consume`, `owned` or `borrowed<source>` … Until they
> land, **every return is owned, which is why view-like operations in the standard
> library return copies.**

That sentence is the whole problem statement, written by us eleven months ago and
still true.

### 2.2 What already exists, unwired

- **`Ownership::Borrowed`** (`src/analysis/coll_storage.rs`) is a reserved arm;
  nothing produces it.
- **`borrow_result_summaries`** (`src/hir/owned_storage.rs:974`) already derives
  the set of callables whose *every* return is a bare parameter identifier — a
  body-level proof that the result aliases an input, with no annotation.
- **Zero-copy slicing** exists (`docs/architecture/slicing.md`): a contiguous
  `data[a:b]` is a pointer rebase; strided gathers copy. So the runtime shape of a
  view is already supported where the compiler can prove it.
- **#235** makes the runtime keep an ancestor's owner on a borrowed return.

So the pieces for *derivation* are in place; the pieces for *naming* are not.

### 2.3 The nearest precedent: elision beats annotation

Rust's reference states the rule directly
(<https://doc.rust-lang.org/reference/lifetime-elision.html>): each elided
parameter lifetime becomes distinct, and **"if there is exactly one lifetime used
in the parameters … that lifetime is assigned to all elided output lifetimes"**,
with a receiver rule for methods. The language did not ask programmers to write
the obvious case; it derived it and reserved annotation for ambiguity.

That maps onto Briev exactly:

- one input → no annotation needed; the borrow source is unambiguous;
- several inputs → the source must be *named*, or the return is not a borrow;
- no inputs (allocation) → owned.

Attempted fetch of Koka's documentation (which infers borrows under Perceus) was
not usable — the book page is image-embedded HTML and returned no text worth
citing. **Recorded as unverified.** The design below does not depend on it, but
Koka's borrow inference is the closest published analogue and worth a proper read
before implementation.

### 2.4 The gap between "a view" and "a borrowed type"

Three separate questions are often conflated; the PRs show they are separable:

| Question | Answered today by | Needs Wave 2? |
|---|---|---|
| Can a value *be* a view over another's bytes? | slices, and `(offset, len)` pairs (#233) | no |
| Does the runtime keep the owner alive long enough? | #235 (frame-chain owner preservation) | no |
| Can a *signature* promise the result borrows input `i`? | nothing — SPEC §14.1 says so | **yes** |
| Is a borrow from a *foreign* callee trustworthy? | nothing (no body to inspect) | **yes** |

The first two are the demand; the last two are the gap. That is a much smaller
Wave 2 than "implement the five-word algebra", and it is the only part the PRs
cannot work around.

---

## 3. Recommended shape (for discussion, not decided)

**Derive the borrow, disclose only the ambiguity.** On the evidence above, a
`borrowed<source>` keyword required for the common case would be a
keyword-beaten default — Golden Rule 2's failure by another name. The shape that
matches both the SPEC's own preference for derivation and Rust's elision rules:

1. **Infer** from the body: `borrow_result_summaries` already proves the
   single-source case. Extend it to `(callee, param index)` rather than a bare
   set, so the *source* is known, not just "some borrow".
2. **Require the keyword only where inference cannot decide**: several candidate
   inputs, or a foreign callee with no body. There `borrowed<source>` names the
   input — the same job as an explicit lifetime parameter in Rust.
3. **Consume the fact** where it changes codegen: a call whose result is borrowed
   must not insert a release, and `Ownership::Borrowed` becomes producible (the
   arm exists already).
4. **Keep the guard**: a borrowed value escaping its source's scope is the one new
   error this introduces, and it should be a diagnostic with the proof, not a
   runtime surprise — the same standard as the W3′ escape veto.

### Invariants this would need (each with its disproof, per Golden Rule 27)

1. A call whose result is derived-borrowed inserts **no** release. →
   `borrowed_return_is_not_released` (force the inference off → the release
   reappears).
2. A caller that stores the borrowed result past the source's frame is **rejected**
   with the source named. → `borrowed_return_escaping_its_source_is_rejected`
   (remove the source binding → the diagnostic loses its proof).
3. The derivation never claims a borrow it cannot prove: two candidate inputs
   without a keyword stays owned. → `ambiguous_borrow_source_stays_owned`.
4. #235's runtime property holds: a borrowed result keeps its ancestor's owner. →
   the existing `returned_storage()` fixture, which is already in the PR.
5. No emission change for programs with no borrowed returns. → the 21 pins.

### Risks

| Risk | Why it matters here |
|---|---|
| The runtime gains a second owner model | #235 narrows the transfer scan; if the frontend also starts refusing to release, the two must agree or a value is freed twice / never |
| `borrowed<source>` becomes mandatory in practice | the stdlib would annotate everything, and the keyword becomes the default — the rule-2 failure |
| Views outlive buffers in the *interpreter* | the interpreter has no frame chain; `Ownership::Borrowed` there needs its own rule or an explicit refusal (as `StringData#` has) |
| Skeleton churn per PR | every borrowed-return change moves pins; the re-refresh discipline is the only way to keep the gate meaningful |

---

## 4. Open questions for the owner

1. **Scope**: is Wave 2 "derived borrowed returns + the source-naming keyword"
   (the gap above), or the full five-word algebra (`consume`, `shared`, FFI
   categories)? The former is a leg; the latter is a quarter.
2. **Order**: #235 is CI-green and closes a real crash. Does it land first (re-
   refreshing pins after), with Wave 2 designed against the post-#235 runtime?
3. **The #233 precedent**: if stdlib offset-views reach the same numbers without a
   type-level borrow, is Wave 2 still worth its cost — or should the effort go to
   making offset-views the blessed pattern and reserve the language feature for FFI
   only? This is the question the measurements actually raise.

---

## 4b. Landing results (2026-12-12, same day)

Four of the five PRs are merged into main with the order and gates this note
prescribed:

| PR | Merge | Verification on the merged tree |
|---|---|---|
| #235 | `8fb866797` | pins byte-identical with **no refresh**; 162/162 reclamation lib tests; 55/55 `daily_use_smoke` incl. the 1354 s corpus run |
| #229 | `c2cc1984f` | pins unchanged; census green; tier1 corpus matches the new JSON golden (1582 s) |
| #230 | `f305ec8ab` | **the ratchet fired at ceiling 0** on its two new layout sites — both MIGRATED to `StringData#` instead of raising the ceiling; corpus green alone (2239 s) |
| #233 | `ad99151c5` | new files only; `brievc test tests/tier1/json_view.bv` PASS; pins unchanged |

The prediction that #230 would raise the ceiling was right about the *sites* and
wrong about the *response*: migration was cheap, so the ceiling stayed 0. That is
the ratchet doing its job — it forced the question, and the answer was better than
the plan's.

**#234 is now MERGED (`ac610394a`), and the conflicts were smaller than they
looked**: one block per file, five of them unions, and the sixth (node_set.rs) was
a stale branch point rather than a divergence — #234 predates Stack A's paged
implementation and its new pass never touches the node set. The real work was three
API adaptations inside their pass (a `Rc`-wrapped `variant_types`, `named_memory`
replaced by today's `memory[root].store_field` via `Constraint::FieldStore`, and
`BorrowingSyscall` arms in two matches). Verified: 122/122 reclamation lib tests,
both runtime fixtures (`returned_storage` and `replace_generations`) side by side,
21 pins refreshed after inspecting the `global_init_complete` drift, 4218/4218
library tests and the tier1 corpus green. Superseded text follows.

**#234 was, before the merge, the unmerged one: six real conflicts**, including
`src/analysis/reclamation.rs`, `src/analysis/reclamation/walk.rs`,
`node_set.rs` and `src/backend/llvm/reclamation.rs`. It was cut before today's
reclamation work (the `BorrowingSyscall` constraint, the ownership switch), so the
overlap is semantic, not textual. Resolving a compiler pass by hand at the end of a
session is the failure this project's rules exist to prevent: the merge was
aborted and the tree left at `ad99151c5`.

Two ways forward, the owner's call:

Both options were superseded: the take-as-a-leg path was taken and completed the
same day, with the author's PR content intact and the adaptations recorded in the
merge commit.

## 5. What I did not do

- Did not read #229 or #234 in detail.
- Did not verify Koka's borrow-inference specifics (fetch returned no usable text).
- Did not run any of the PRs' branches, so their claims are quoted, not reproduced.
