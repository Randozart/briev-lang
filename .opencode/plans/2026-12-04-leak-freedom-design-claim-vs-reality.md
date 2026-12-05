# Did we design leaks out of Briev?

**Date:** 2026-12-04 · **Mode:** RESEARCH (Markdown only, no code changes)
**Question (owner):** *"A contributor mentioned large memory leaks in Briev, but didn't we
design Briev to prevent that?"*

**Short answer.** We designed **silent** leaks out. We did not design leaks out.
Those are different claims, and the difference explains both why a contributor can
observe multi-MB growth while the design documents say "no silent leaks", and why the
growth they observed was real. The design is a *reporting* contract plus a *scoped*
reclamation contract — not a universal leak-freedom theorem. Two of the three real leaks
found this week were **analysis bugs that broke the reporting contract** (a value reported
as reclaimed that was in fact unreachable), and one is a **stdlib API-pairing gap** that the
model handles correctly but the library does not yet expose.

---

## 1. What Briev actually promises

The claim is narrower than "no leaks", and it is stated twice, in two different documents.

**(a) Reclamation follows lifetime — for the lifetimes we model.**

> `Frame`/`TxnBody` are reclaimed by the txn bump arena; `StateField` by an owned slot
> (threading or proven free-on-overwrite) plus a scheduled final free;
> **`Program`/`Unknown` are boxed and leaked, reported by diagnostics**; `External` is
> boundary. No tracing GC. A runtime refcount is permitted only as a proven, opt-in
> fallback for shapes that must be shared (D31)…
> — `docs/architecture/value-destination-ownership-decision-record.md:957` (D30)

D30 is explicit that one whole class — `Program`/`Unknown` — **is left to leak on
purpose**, and that the compensating mechanism is a diagnostic, not a deallocation. That is
a deliberate, documented policy. A reviewer reading only the summaries ("no GC", "no
pervasive refcount") can easily read it as "no leaks", but the document does not say that.

**(b) No *silent* leaks — the fallback is always reported.**

> `memcheck` and strict profiles report, per value/lifetime, the proven deallocation point
> or the fallback with its reason. **No silent leaks.**
> — `docs/architecture/value-destination-ownership-decision-record.md:966` (D31)

D31 is the actual invariant. Its subject is *visibility*, not *absence*. The promise is:
if the compiler cannot prove a deallocation point, you will be told which value, which
lifetime, and why. This is a far weaker — and far more achievable — claim than "leaks
cannot happen", and it is the one that should be defended.

**(c) The allocation strategy itself keeps heap the exception.**

> The LLVM backend's memory strategy is: **%State lives on the stack; heap allocation is
> the exception, not the rule.** … Heap allocation (`malloc`) is reserved exclusively for
> runtime-sized dynamic structures (collections, strings, enum variants).
> — `docs/architecture/llvm-memory-management.md:106`

This is the deepest structural reason leaks are *rare* in Briev, and it is worth naming as a
separate design property from reclamation. Most programs allocate nothing on the heap in the
hot path because program state is a single `alloca` promoted to SSA by `mem2reg`+SROA. The
leak surface is therefore the **runtime-sized dynamic structures**: collections and strings.
That is exactly where every leak this week was found (see §3). The design worked as
advertised: leaks concentrate precisely where heap allocation concentrates.

**(d) The mechanism.** Reclamation is a per-region arena with a thread-local current region:

```
@__briev_region_current        — src/backend/llvm/reclamation.ll:5
@__briev_region_active         — src/backend/llvm/reclamation.ll:6
__briev_region_enter           — src/backend/llvm/reclamation.ll:57
__briev_region_suspend         — src/backend/llvm/reclamation.ll:71
__briev_region_adopt           — src/backend/llvm/reclamation.ll:91
__briev_region_free            — src/backend/llvm/reclamation.ll:117
__briev_region_leave           — src/backend/llvm/reclamation.ll:209
```

A callable is either a **reclaimable region** (entered/left, its allocations freed on exit)
or an **escape barrier** (`__briev_region_suspend`: allocations must outlive the call,
because the callee may retain them). Which one it is, is decided statically:

- `plan()` — `src/analysis/reclamation.rs:363`; `escape_barriers` derived from
  `allocation_owner` at `:375`; publishers at `:381`.
- `classify()` — `src/analysis/reclamation.rs:434`; a callable with a caller-owned payload
  becomes a barrier via `"result image or payload can be caller-owned"`
  (`src/analysis/reclamation.rs:456`).

So: **leak-freedom in Briev is a property of the barrier/reclaim classification.** Every
allocation lives in exactly one of two worlds — a region that will be freed, or a barrier
whose allocation is (correctly) allowed to outlive the call. The whole guarantee reduces to
one question per callable: *is this classification sound?*

That is the crack. The classification is the single point of failure, and it has no
counterpart in the type or the contract — it is inferred.

---

## 2. Why a contributor can hold a false belief, and why they are still right

The contributor's mental model is almost certainly: *"stack state + regions + no GC ⇒ no
leaks."* That model is right about the common case and wrong about the boundary. Three
distinct things can produce growth in a running Briev program, and only one of them is a
design gap:

| Class | What it is | Does the design address it? |
|---|---|---|
| **C1 — false barrier** | The classifier calls a reclaimable callable an escape barrier. The region is suspended, nothing is freed, and **no diagnostic fires** because the value was never labelled a fallback. | No — this *violates* D31. It is a compiler bug, and it is silent. |
| **C2 — unmodelled intrinsic arity** | An intrinsic form the walker does not model (`Alloc#` with 2 args) is declared `unsupported()` → the whole callable becomes a barrier. Same silent growth as C1, different trigger. | No — also violates D31. Compiler bug. |
| **C3 — API pairing gap** | The model is correct; the stdlib offers a converting function that *cannot* free (documented as reusable), and the caller has nothing to call. | Partly — D30 says `Program`/`Unknown` leaks are *reported*; here neither the value's lifetime nor the missing free is surfaced. |

C1 and C2 are the important finding. **A false barrier is strictly worse than a known
unmodelled leak**, because it destroys the very signal D31 depends on. When `classify()`
says "barrier", the diagnostic subsystem concludes "reclaimed by design", and the value
drops out of the report. The compiler is then not merely failing to free — it is *asserting*
that it freed. That is the precise sense in which the contributor's leak is a **design
defect and not an accepted boundary**: D30's leak is reported; C1/C2's leak is not.

---

## 3. Evidence — four leaks, mapped onto the taxonomy

### 3.1 C1: printing was modelled as escape (issue #218, FIXED `9d6563337`)

A loop that built a string and printed it grew without bound. The string was a region
allocation; the printer entered the escape-barrier path, so `__briev_region_suspend` fired
and the region was never freed. Diagnosis: `Print#`'s helper row exists for **liveness
rooting**; the walker *also* copied each argument into the helper's parameters, creating an
alias edge into the printed value. That alias made `classify()` answer
`"result image or payload can be caller-owned"` (`src/analysis/reclamation.rs:456`), i.e. a
barrier. One leaked string per call.

The fix removed the argument copy for `Print#` only (call edges stay), and taught
`Graph::syscall` that a **synchronously borrowing** syscall does not escape its buffer —
matching `config/memory-effects.toml`'s `synchronous_borrowing` set. 50 000 iterations of
build-and-print now hold flat at 1780 kB; the fixture
`tests/fixtures/load/reclamation_print_loop.bv` is the ratchet.

**What this reveals about the model:** the graph had two categories — *escape* and
*nothing*. `write(2)` is neither: it **observes without retaining**. LLVM makes this a
first-class third category and gives a frontend the vocabulary for it:
`captures(none)` (the callee does not retain the pointer's provenance),
`memory(argmem: write)` / `writeonly` (may write, does not read, and the effect is not
observable outside the call), and `nofree`
(<https://llvm.org/docs/LangRef.html#parameter-attributes>). Briev's reclamation graph has
no "write sink" edge kind, so a write sink had to be squeezed into one of two kinds — and it
was squeezed into the wrong one. That is the design gap #218 exposed, and the fix
approximated `captures(none)` by removing the copy rather than by naming the concept.

### 3.2 C2: `Alloc#` with two arguments is "unsupported" (issue #220, OPEN)

`lib/std/coll_arena.bv:17` and `:60` call the two-argument form `Alloc#(need, Malloc)`. The
walker's intrinsic arm is:

```rust
"Alloc#" | "Malloc#" => {
    if args.len() != 1 {
        self.unsupported();
    }
    return self.graph.allocation(self.owner);
}
```
— `src/analysis/reclamation/walk.rs:1404–1408`

`unsupported()` marks the owner and captures all its inputs
(`src/analysis/reclamation/walk.rs:1553`), which makes the owner a barrier. So `coll_alloc`,
the foundation of the whole collection runtime, is classified as escaping. Every collection
backing store is therefore unreclaimable — in both the old and the new backing.

The second, independent defect is in the stdlib itself:

```briev
let nd: Int = coll_alloc(8 * new_cap);   // lib/std/cast_lanes.bv:1283
…
Store#(handle, nd, 8);                   // :1289  — old_data overwritten
Store#(handle + 8, new_cap, 8);          // :1290
```
— `lib/std/cast_lanes.bv:1267` (`coll_resize`)

`old_data` is loaded at `:1272`, copied from, and then **never freed**. Even with a sound
classifier this is a genuine leak: geometric growth abandons the previous block. Repro
reported in the issue: `N=2000 K=200` → 8.1 MB, `N=8000 K=200` → 31.7 MB (≈4 KB/iteration),
mitigated today only by calling `coll_arena_begin`/`coll_arena_reset` explicitly.

So #220 is *both* a C2 and a plain missing `Free#`. Fixing only the classifier would convert
a silent leak into a reported leak; fixing the classifier without adding the free leaves a
reported leak; both are needed.

### 3.3 C3: StringBuilder cannot release its final buffer (issue #216 follow-up, OPEN)

`BUGS.md:110`. The #216 rewrite made the builder own a real `Malloc#` buffer and grow
geometrically. `builder_ensure` correctly frees the *old* block on growth, and `to_string`
copies the live bytes out — but nothing releases the **final** block, because `to_string` is
documented as leaving the builder reusable and therefore must not free it. Every completed
builder retains up to ~2×n bytes for the process lifetime.

This is not an analysis bug. It is the classic "into"-gap: the consuming variant is missing.
The sketch already recorded in `BUGS.md:124` is `into_string` = `to_string` + `builder_free`.
Note the leak is one buffer *per conversion*, so a long-running server converting a 200 KB
JSON payload per request retains ~256 KB per request — unbounded in wall time, which is
exactly the shape a contributor would describe as "large memory leaks".

### 3.4 Also on the books

- `docs/plans/2026-11-05-structured-value-lifetimes.md` records a JSON catalogue probe with
  **16 683 lost bytes**, with slices modelled as fresh allocation plus backing alias — the
  same "alias edge looks like escape" pattern as #218.
- `docs/architecture/llvm-memory-management.md:1288–1297` documents the *same* failure mode
  in the container path: a scalar element read inherited its container's storage
  provenance, the container's owner became an escape barrier, and the frame was suspended
  without reclaiming — "the load-harness collector's per-sample leak". Fixed by the
  `container_storage` exclusion set, with the standing instruction to add future
  storage-only relations there. This is the closest existing precedent for R2.
- `docs/plans/2026-11-09-reclaim-published-storage.md` records `record_incoming_store`
  (`src/analysis/reclamation/walk.rs:574`, called from `:553`) marking the publishing
  callable a barrier, with
  the barrier justified only **conditional on receiver lifetime** — the same over-eager
  barrier shape as #218, still keyed to a proof the current analysis does not carry.

Two of the last four entries in the same bug class share one root cause: **an alias into
incoming storage is treated as unconditional escape.** That is a pattern, not two accidents.

---

## 4. Where Briev actually stands

Stated precisely, the design provides:

1. **Heap is exceptional by construction** (`llvm-memory-management.md:106`). Most programs
   have no heap allocation in the hot path at all. Leak surface = collections + strings.
2. **Scoped reclamation** for `Frame`/`TxnBody`/`StateField` lifetimes (D30). Sound as far
   as the barrier classification is sound.
3. **No silent leaks** for values the compiler *models* as fallbacks (D31) — the values it
   consciously leaves to `malloc` and reports.
4. **Valgrind as the external oracle** — `docs/guides/memory-defect-campaign.md:21` names
   memcheck the *primary oracle*, and `:31` explains why ASan cannot check the emitted
   module (ASan on a `.ll` input only links the runtime; it does not instrument the accesses).
   The oracle's own taxonomy is exactly the vocabulary the design needs: *definitely lost*,
   *indirectly lost*, *possibly lost*, *still reachable*
   (<https://valgrind.org/docs/manual/mc-manual.html#mc-manual.leaks>). A suspended region's
   allocation is "still reachable" at exit — which is why memcheck's summary alone does not
   catch C1; only the runtime growth check in
   `tests/reclamation_runtime.rs` did.

The gap between that list and "we designed leaks out" is items 2 and 3's **precondition**:
both are only as good as `classify()`. And nothing in the compiler currently asserts that
`classify()` is *sound* — it is inferred from a graph, with no counter-check.

That is also why the comparison to other systems is clarifying rather than reassuring. Every
managed-or-analysed system has had to state the same distinction explicitly:

- **Rust** does not promise "no leaks". `mem::forget` is deliberately *safe*: *"forget is not
  marked as `unsafe`, because Rust's safety guarantees do not include a guarantee that
  destructors will always run"* (<https://doc.rust-lang.org/std/mem/fn.forget.html>). Leak
  prevention in Rust is a *drop-glue discipline*, not a soundness invariant — and `Box::leak`
  exists precisely to opt out (<https://doc.rust-lang.org/std/boxed/struct.Box.html>).
- **C-family with Valgrind** has no leak guarantee at all, only a *detector* — and the
  detector's four-category taxonomy is the same reporting contract D31 states.
- **LLVM** gives frontends the exact three-way vocabulary the reclamation graph lacks:
  *does not retain* (`captures(none)`), *does not read* (`writeonly`/`memory(argmem: write)`),
  *does not free* (`nofree`) — as **call-site attributes**, i.e. declared at the site where
  the knowledge lives, not inferred
  (<https://llvm.org/docs/LangRef.html#parameter-attributes>).

Briev is in the same position as all of them: leak-freedom is not a theorem you get from a
memory strategy, it is a set of discipline obligations you either discharge or report. Briev
chose "report" (D31) — which is the right choice — but has not yet made the report
*trustworthy*, because the classification that gates it can be wrong in silence.

---

## 5. Recommendation — what would make the claim honest and keep it true

Ordered by leverage. Nothing here is approved work; each is a candidate for a plan.

**R1 — Assert the classification, don't just infer it (closes C1/C2 as a class).**
Add a counter-check that every callable *classified as a barrier* has at least one proven
escape reason, and every callable *classified as reclaimable* passes a region-liveness
check. The existing `plan_parity` (`src/hir/reclamation.rs:362`) proves the AST and HIR
walkers *agree*; nothing proves either is *right*. A gate that only checks agreement between
two copies of the same inference is a floor of zero.

**R2 — Give write sinks their own edge kind (the missing third category).**
`captures(none)` / `writeonly` / `no-escape-on-observe`. #218 was worked around at one
intrinsic; the concept is general (`write`, `store` families, `Print#`, loggers, metrics).
The pattern fix is a graph edge kind, not an `if intrinsic == "Print#"`. Per Rule 15 this
must be data (`config/memory-effects.toml`), not a Rust name match.

**R3 — Model intrinsic arity instead of `unsupported()`-ing it.**
`Alloc#`'s allocation-strategy second argument (`Malloc`, `Arena`) does not change the
*lifetime* question at all — it selects a pool. Treating a pool selector as "unmodelled
callable" is a category error that costs the entire collection runtime. This is the single
highest-value fix on the board: it is one match arm and it unblocks #220's classifier half.

**R4 — Make the report cover the C3 shape.**
A lifetime that is neither reclaimed nor a declared `Program`/`Unknown` fallback is
currently invisible. D31's promise ("per value/lifetime, the deallocation point *or* the
fallback") is not yet implemented for "owned buffer outliving a documented-reusable
accessor". `into_string` (sketched at `BUGS.md:127`) is the library-side fix; a diagnostic for
"owned image released by nobody" is the compiler-side fix.

**R5 — Name the exception in the user-facing docs.**
`docs/architecture/` states the policy correctly (D30/D31). Nothing user-facing says "Briev
prevents *silent* leaks; a `Program`-lifetime image is heap and reported". A contributor who
reads only the architecture principle at `llvm-memory-management.md:106` will conclude
"no leaks" and then file a perfectly correct bug report that we have to explain away. Stating
the three classes in §2 of this note in one user-facing paragraph converts a confusing bug
report into an expected one.

---

## 6. Citations

**Local (verified this session)**

| Claim | Location |
|---|---|
| Reclamation follows lifetime; `Program`/`Unknown` boxed and **leaked**, reported | `docs/architecture/value-destination-ownership-decision-record.md:957` (D30) |
| "No silent leaks" — reporting contract | `docs/architecture/value-destination-ownership-decision-record.md:966` (D31) |
| `%State` on the stack; heap is the exception | `docs/architecture/llvm-memory-management.md:106` |
| Embedded targets ban heap entirely | `docs/architecture/llvm-memory-management.md:684` |
| Valgrind is the primary oracle; ASan cannot check a `.ll` module | `docs/guides/memory-defect-campaign.md:21,31,41` |
| Region primitives (enter/suspend/adopt/free/leave) | `src/backend/llvm/reclamation.ll:5,57,71,91,117,209` |
| `plan()` / `escape_barriers` / `publish_only` | `src/analysis/reclamation.rs:363,375,381` |
| `classify()` and the caller-owned-payload barrier | `src/analysis/reclamation.rs:434,456` |
| `Alloc#` arity ≠ 1 ⇒ `unsupported()` | `src/analysis/reclamation/walk.rs:1404–1408` |
| `unsupported()` captures all inputs, marks owner | `src/analysis/reclamation/walk.rs:1553` |
| `record_incoming_store` marks the publisher a barrier | `src/analysis/reclamation/walk.rs:574` (call site `:553`) |
| Same failure mode in the container path: element read → container owner becomes a barrier → per-sample leak | `docs/architecture/llvm-memory-management.md:1288–1297` |
| `coll_resize` abandons `old_data`; 2-arg `Alloc#` | `lib/std/cast_lanes.bv:1267,1272,1283,1289` |
| Arena runtime uses 2-arg `Alloc#` | `lib/std/coll_arena.bv:17,60` |
| #218 (printing = escape, FIXED) | `BUGS.md:1` |
| StringBuilder final-buffer leak (OPEN) + fix sketch | `BUGS.md:110,127` |
| JSON catalogue probe: 16 683 lost bytes | `docs/plans/2026-11-05-structured-value-lifetimes.md` |
| Publish barrier conditional on receiver lifetime | `docs/plans/2026-11-09-reclaim-published-storage.md` |

**Web (fetched this session)**

| Claim | URL |
|---|---|
| `captures(none)`, `writeonly`, `memory(argmem: write)`, `nofree`, `noalias` — the three-way retain/read/free vocabulary | <https://llvm.org/docs/LangRef.html#parameter-attributes> |
| Leak taxonomy: definitely / indirectly / possibly lost, still reachable | <https://valgrind.org/docs/manual/mc-manual.html#mc-manual.leaks> |
| `mem::forget` is safe — Rust does not guarantee destructors run | <https://doc.rust-lang.org/std/mem/fn.forget.html> |
| `Box::leak` — deliberate, safe leak escape hatch | <https://doc.rust-lang.org/std/boxed/struct.Box.html> |

**Not verified this session** (named only so the gap is honest): Koka/Perceus reference
counting, Tofte–Talpin region inference, Swift ARC and Go GC framing, `bumpalo`/`typed-arena`
arena-crate APIs, Cyclone's region experience report. No claim above rests on them.

---

**Conclusion.** Briev designed **silent** leaks out; it did not design leaks out. The
invariant that exists (D31) is a reporting contract, and the two defects found this week
(#218, #220) broke it by *mis-classifying* — a false escape barrier makes the compiler claim
a region was reclaimed when it was not, which is strictly worse than a reported leak. The
contributor is right that Briev leaks large amounts of memory; we are right that Briev was
designed so that it should not do so *silently*. Closing the gap means asserting the
classification (R1), giving write sinks a third edge kind (R2), modelling `Alloc#`'s pool
argument (R3), and reporting the owned-buffer-with-no-releaser shape (R4).
