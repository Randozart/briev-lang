# 2026-12-07 — Reclamation ownership-class elimination: research notes

**Status:** RESEARCH. Read-only. No code accompanies this document.

**Source:** Discussion document on the fork branch `fork/docs/reclamation-ownership-class`
(`dd4bc347f`), authored by odecode. Predecessor: `docs/plans/2026-12-04-escape-partitioned-regions.md`.

## 1. The claim, in one sentence

The "many independent leaks" framing is wrong. The fixes (#218, #221/#222, #223, #224,
aggregate-return escape partitioning) are **successive manifestations of one class**: a
reclamation decision procedure that falls back to *unproven ⇒ untracked (leak)* at
function granularity. Each patch widens what the conservative decision procedure can
prove, but the residual is always the same class again.

## 2. Grounding in the current codebase

### 2.1 The decision structure

`src/analysis/reclamation.rs:600` (`classify`): the callable is either a **region**
(its frame owns and frees allocations) or a **barrier** (the caller's region is
suspended; allocations fall back to plain `malloc` with no owner). The fallback
is encoded in the early-return paths:

- `handle_returns` + no transfer candidate → reason "result image or payload can be
  caller-owned" → **not a region, not a barrier** → lowers as INHERIT, but the
  allocation is untracked (the caller's region is active, so the allocation lands
  in the caller's region, but the escape means the caller's frame may not outlive
  it — the allocation is effectively untracked).
- `call_closure` intersects `unsupported` → reason "callee effects are not
  classified" → **not a region** → same untracked fallback.
- `allocations` empty → early return → **not a region, not a barrier** → INHERIT,
  no allocations to track.

The **barrier** is the *positive* assertion: "this callable's allocations escape,
so suspend the caller's region." But the **non-region, non-barrier** callable is
the *negative* fallback: "we cannot prove this callable's allocations are safe,
so do nothing." That negative fallback is the class.

### 2.2 The D31 soundness gate

`src/analysis/reclamation.rs:854` (`assert_plan_soundness`): a barrier without a
recorded reason is an unexplained suspend — the compiler asserts a reclamation it
cannot justify. This is a **reporting** gate: it catches *barriers* without reasons,
but it does not catch *non-region, non-barrier* callables whose allocations are
silently untracked. The D31 gate is necessary but not sufficient for class closure.

### 2.3 The per-site pass (in-flight on the codebender fork)

The discussion document cites a per-site allocation-partitioning pass
(compiler `codebender` @ `49d7050a0`) that threads the `Alloc#`/`Malloc#`
`analysis_id` into the graph, records escaping sites in
`ReclamationPlan.untracked_allocations`, and emits `; briev.untracked_alloc` so
those sites stay plain `malloc` while the enclosing region owns the rest.
Measured: **40.0 → 36.4 KB/turn**, barriers **113 → 104**.

It stopped at the **construction-site identity gap**: returned aggregates
(`TurnStep`, `StreamCall` copy) and publisher/incoming stores carry no
`analysis_id`, so the partition cannot mark them. A site the decision procedure
cannot *name* falls back to a barrier — the concrete form of "unproven ⇒ untracked."

### 2.4 The six manifestations

| manifestation | nature | current status |
|---|---|---|
| implicit-receiver member defns unclassified | rule gap | fixed (#225 PR) |
| publisher stores suspending their whole call subtree | rule gap | fixed (#225 PR) |
| call images barring their owners | rule gap | fixed (#225 PR) |
| HIR `global()` external-storage seed divergence | walk-parity gap | fixed (#225 PR) |
| i64 aggregate-handle stores into `%State` | rule gap | fixed (#225 PR) |
| loop-carried builder buffers in recursive folds | rule gap (SCC) | **open** |

The first five are addressed by the aggregate-return escape partitioning PR (#225).
The sixth (loop-carried SCC) is the residual that the per-site pass cannot close
because it has no construction-site identity.

## 3. The four directions, evaluated against the codebase

### 3.1 Change the fallback: "unproven" must never mean "untracked"

**Leverage: highest.** The sound degradation is **coarser ownership**, not **no
ownership**. Concretely:

- A callable the proof cannot place is promoted to the **coarsest owner provably
  safe** (enclosing iteration → turn → session). A missed escape then costs a
  *later* free, never a leak.
- This requires a **sound, conservative promotion analysis** (over-promote rather
  than under-own). The current `classify` already has the machinery: the
  `call_closure` + `allocation_owner` + `reachable` pipeline computes exactly the
  escape roots (return, incoming, global). The missing piece is the **promotion
  lattice**: instead of falling through to INHERIT (untracked), the callable is
  assigned to the shortest enclosing region that provably outlives the allocation.

**Risk:** the tier lifetimes must nest. A coarse owner must provably outlive every
value it owns. If the promotion analysis is not sound (i.e., it under-promotes),
the result is a use-after-free, which is strictly worse than a leak.

**Measurement:** what fraction of untracked bytes are genuinely long-lived
(transcript, `%State`) versus transient-but-unproven? If transient dominates and
the rooted set is tiny, the promotion collapses the class. If the rooted set is
large, only precise promotion (4.1 + 4.3) helps.

### 3.2 Make the untracked set closed and gated

**Leverage: high.** The class recurs because its failure mode is invisible: the
compiler quietly emits plain `malloc` for anything it cannot classify. If instead
**every** allocation had to be either region-owned or on an **explicit promotion
list**, a new manifestation would **fail the build** (or trip a leak counter),
not leak.

This is the leak-domain version of the project's own "gates assert a positive
floor" rule. Concretely:

- Add a `ReclamationPlan.untracked_allocations: BTreeSet<Node>` field (the per-site
  pass already has this).
- Add a compile-time assertion: **every** allocation in the program is either
  (a) owned by a region, or (b) in `untracked_allocations` with a recorded reason.
- The `untracked_allocations` set is enumerated, finite, and enforced.

**Relationship to D31:** D31 asserts that every *barrier* has a reason. The closed
untracked set extends this to *all* allocations: every allocation must be
*accounted for* — either region-owned or explicitly untracked with a reason.

### 3.3 Unify the special cases into one escape/promotion lattice

**Leverage: high.** Implicit receivers, call images, globals, publishers, and
loop-carried buffers are all instances of **one** rule: *value flows to an escape
root ⇒ promote*. Define the roots once (return, incoming, global/`%State`,
loop-carried), compute per-site reachability, and solve it as a **fixpoint over the
call-graph SCCs** so recursion/parse loops receive summaries instead of being
barred.

**Missing piece:** the interprocedural fixpoint. The current `call_closure` is a
single-pass BFS from the caller; it does not solve SCCs. The loop-carried SCC
manifestation (the sixth in the table) is exactly this: a recursive fold that
carries a builder buffer across iterations cannot be classified because the
`call_closure` sees the self-call as a barrier (it is not yet a region), so the
builder's allocations are untracked.

### 3.4 Arena-with-roots as the base tier

**Leverage: moderate.** Default = owned by the **shortest enclosing region**;
"escape" = membership in the **persistent root set** (`%State`, transcript). At
turn end, free everything not rooted. This eliminates the class *by construction* —
transients need no escape proof, only a root set.

**Tension:** the collection arena was previously **rejected as a TUI workaround**
(2026-12-04 plan, §Problem). This is a different proposal — the arena as the
*ownership model*, not a patch over a missing proof. The key distinction: the
arena-with-roots model does not *skip* the escape proof; it *replaces* the
per-callable boolean with a per-allocation root-set membership test.

## 4. What to measure first

1. **Fraction of untracked bytes that are genuinely long-lived.** Run the codebender
   TUI with a runtime "untracked bytes" counter (or an ASan leak report filtered by
   allocation site). If transient dominates, direction 4.1 (promotion) is the win.
   If the rooted set is large, only 4.3 (SCC fixpoint) helps.

2. **Can the runtime free a coarse tier cheaply?** The runtime has
   `__briev_region_export` (unlinks records from a region). Is there a coarse
   equivalent that frees all non-rooted allocations in one pass? If not, the
   promotion analysis needs a runtime primitive.

3. **Can `%State` writes serve directly as the root set for a turn-scoped arena?**
   If so, the arena-with-roots model (4.4) is implementable without a new escape
   proof.

4. **Where to assert the 4.2 invariant?** A compile-time check on the emitted
   barrier/allocation set, or a runtime "untracked bytes" counter? The compile-time
   check is stronger (fails the build), but it requires the plan to enumerate every
   allocation. The runtime counter is weaker (detects leaks at runtime), but it
   works even for allocations the plan cannot name.

## 5. Relationship to in-flight work

- **PR #225** (aggregate-return escape partitioning) addresses manifestations 1–5
  (implicit receivers, publishers, call images, HIR global seed, i64 aggregate
  handles). It is the "one more patch" that the discussion document argues does
  not close the class.
- **Per-site allocation partitioning** (codebender fork @ `49d7050a0`) is a step
  of direction 4.3. It stopped at the construction-site identity gap.
- **This research** identifies the missing pieces: (a) a site identity for
  construction sites (4.3), (b) the interprocedural fixpoint (4.3), (c) the
  fallback change (4.1), and (d) the enforcement of a closed untracked set (4.2).

## 6. Open questions

- Is the per-site pass's `untracked_allocations` set the right primitive for 4.2,
  or does it need to be a **promotion list** (4.1)?
- Can the SCC fixpoint (4.3) be solved without changing the `call_closure`
  machinery, or does it require a new pass?
- Is the arena-with-roots model (4.4) compatible with the existing region/transfer/
  iteration region machinery, or does it require a new ownership tier?
- What is the minimal change that closes the class? Is it 4.1 + 4.2 (promotion +
  closed set), or is 4.3 (SCC fixpoint) required as well?
