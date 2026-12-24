---
schema: "codex-work-plan/v1"
created_at: "2026-12-24T10:26:21+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "ecc7beb9cea2fc2a05028c38f310a7816f27ea34"
supersedes: []
superseded_by: []
related:
  - "docs/architecture/proof-efficiency-inventory.md"
  - "docs/architecture/briev-capability-frontier.md"
  - "docs/architecture/proof-vs-shape.md"
  - "docs/architecture/derivation-not-recognition.md"
  - "docs/architecture/type-facts.md"
  - "docs/architecture/narrowing-by-proof.md"
  - "docs/architecture/effect-shape-selection.md"
  - "docs/architecture/optimization-prior-art.md"
  - "docs/plans/2026-10-26-proof-consumption-ledger.md"
  - "docs/plans/2026-12-24-075823-benchmark-validity-completion.md"
  - "benchmarks/results/2026-12-24-runtime-rebaseline.md"
---

# Proof-efficiency programme

## Purpose

Make Briev emit lean code by **proving** the facts C's optimizer assumes
under undefined behavior, and by consuming facts C cannot express at all.
The programme is driven by emitted proof deficits — not by benchmark names
or ratios. The canonical research reference is
[`docs/architecture/proof-efficiency-inventory.md`](../architecture/proof-efficiency-inventory.md).

Two questions govern every work package:

1. What observable behavior of the program requires this emitted
   guard/check/load/store/allocation/spill/fence/dispatch/transfer/loop
   shape?
2. Which proof fact (F1–F16 in the inventory) rules out that behavior, and
   which consumer uses it?

Every work package must therefore deliver: a **producer** (or reuse one), a
**value/version-keyed HIR fact**, a **general consumer** (a pass keyed on
semantic properties, never benchmark/type names), **runtime evidence**
(removed or transformed obligation in IR/asm, or a documented `NONE`), and a
**gate with a positive floor and a forced-failure control**.

## What this is not

- Not a benchmark-tuning programme. Benchmarks are detectors and evidence
  sources only; no pass may match a benchmark name, identifier, constant,
  op sequence or algorithm shape (Golden Rules 15, 23, 24;
  [derivation-not-recognition](../architecture/derivation-not-recognition.md) §12).
- Not a strategy-keyword programme. A keyword must express observable
  behavior/intent, never speed (Golden Rule 2). Every improvement here must
  be the default.
- Not a UB/`assume` programme. No `nsw`, `noalias`, TBAA, or fast-math flag
  without a fact valid for the current value version.
- Not a comparator-repair programme. Benchmark-validity fixes (e.g. a C
  reference whose switch was optimized away, or a matched-capacity
  diagnostic) remain under the benchmark-validity work; they do not belong
  in a compiler pass. Where a comparator is found hollow during this work,
  record it as a validity finding and keep the compiler change general.
- Not a big-bang HIR rewrite. The HIR fact layer grows domain by domain
  with parity controls against the AST implementation, per existing
  migration practice.

## Starting point (baseline `ecc7beb9c`, 2026-12-24)

- Clean runtime re-baseline: 44 rows, 38 timed — 21 Briev wins, 17 C wins,
  0 unresolved; 3 correctness-only; 1 native; bridge_glue PASS; bridge_multi
  UNAVAILABLE (Node/koffi absent). Evidence:
  [`benchmarks/results/2026-12-24-runtime-rebaseline.md`](../../benchmarks/results/2026-12-24-runtime-rebaseline.md).
- The inventory's §10 records the IR observations that started this
  programme: the `nbody_newton_accel` CPU fallback running one item per
  reactor firing (and the non-accel twin running 11–13× faster), region
  enter/leave inside `arena_bump`'s loop, two `malloc`s per node in
  `linked_list`, `Result` sret in `spsc_ring`, state reloads in
  `nbody_sqrt_idio`, `sparse_dispatch`'s hollowed C switch, and near-parity
  micro rows. These are *evidence of missing facts/consumers*, not targets.
- Existing machinery: `src/hir/facts.rs` (`HirFacts { values, sinks, types,
  constructors, tail_calls }`, `FactView`), ~60 HIR modules (many still
  AST-authoritative until parity), a proof-consumption ledger (guards
  consumed; ranges/constructors/differences partial; contracts/checks
  static; alias/lifetime/independence OPEN), and a family of `BRIEV_*`
  diagnostic toggles (inventory §11).

## Invariants (apply to every work package)

1. **Default-on.** No user keyword, pragma, or strategy pin may be required
   to obtain the lean form.
2. **Proof-keyed.** The pass keys on IR/semantic facts (alias set, loop
   descriptor, partition formula, range fact), never on names, benchmark
   identities, type names, or op sequences.
3. **Versioned facts.** A fact is bound to the (revision, target, config,
   ABI, value version / declaration identity) that produced it; writes,
   unknown calls, aliases, changed contracts, or changed targets invalidate
   it. No name-keyed fact caches (Rule 26).
4. **No unsound assumption.** Preserve traps, error order, `vol`, atomics,
   `seq` ordering, `hold` laws, Rule 22 concurrency, NaN/FP order, and
   observable memory pressure (peak memory).
5. **Source guards stay.** The optimization consumes the proof in codegen;
   it never asks the programmer to delete the guard (Rule 25).
6. **Ledger discipline.** Every fact family names its producer, consumer,
   evidence and tests; a fact without a consumer is recorded `NONE` with a
   reason or becomes a missing-consumer task.
7. **Prove-and-report.** A failed proof names the defeated term. A pass
   claim is verified independently at its output.
8. **Lane-aware.** Any accel claim applies to both device and CPU lanes
   unless explicitly and soundly lane-scoped.
9. **Gates have floors and disproofs.** Every new gate/ratchet ships with
   the forced-failure experiment that makes it fail and a positive-floor
   check that an empty/zero observation cannot pass (Rule 27).
10. **Corpus discipline.** Use tier-1 fixtures, stdlib, integration
    fixtures, apps and synthetic proof/violation fixtures. Benchmarks may
    be included as unnamed detectors; their names must not enter ranking
    or pass logic.

## Programme-level metrics (what success looks like)

These are proof-deficit metrics, not benchmark ratios:

- **Obligations per 1,000 operations** by family/site kind (target:
  decrease where a sound proof consumer exists).
- **PROVEN_UNCONSUMED count** (producer established a fact, no consumer) —
  target: zero for accepted families.
- **MISSING_FACT with named defeated term** — worklist size and
  classification; target: each defeated term is either a new fact producer
  or a documented genuine limitation.
- **GENUINELY_NEEDED obligations** — target: unchanged/decreasing only by
  real proof gains; must not silently drop.
- **Proof consumption ratio** per family.
- **Compile-time and binary-size guardrails**: per-pass timing budget via
  `BRIEV_PHASE_TIMINGS`; no unexplained code-size growth.

Ratios from benchmarks remain observations; a ratio improvement without a
proof/consumption explanation does not count as completion.

---

## Work packages

Each package lists: goal; keyed-on property; facts/HIR inputs; consumer
changes; verification; non-goals; exit criteria; dependencies. Packages may
be split or delegated, but the interface between producer fact and consumer
must stay explicit.

### PE-0 — Proof-deficit census and ledger v2 (first package; instrumentation only)

**Goal.** Instrument the emitter so every emitted obligation is classified
and the missing facts/consumers become a ranked worklist. No emitted IR
change.

**Keyed-on.** Structural emission-site kind; no names.

**Scope.**
- Add an internal census module (proposed `src/proof_census.rs`, wired from
  `src/backend/llvm/*` and any other emitter that performs the site kind).
- Site kinds (initial set): guard branch/trap; bounds/index check;
  division/remainder; overflow/width conversion; redundant load/store;
  allocation/free/adoption; copy/move/sret; spill; fence/atomic/wait; loop
  structure/vectorization blocker; dispatch/partition branch; accel
  verdict/probe/launch/invalidate; transfer/upload/download.
- Record schema (JSONL; deterministic field order and sorted output):
  `{site_id, program, function, site_kind, obligation, origin (HIR/AST loc),
  key (value/field/callable/loop/region/buffer), fact_id?, status,
  defeated_term?, consumer?, revision, target}`.
- Statuses: `CONSUMED`, `PROVEN_UNCONSUMED`, `MISSING_FACT`,
  `GENUINELY_NEEDED`, `UNKNOWN`.
- Extend existing instrumentation rather than duplicating it:
  `BRIEV_PROOF_LEDGER`, `BRIEV_AUDIT_GUARDS`, `BRIEV_DIAG_*`,
  `BRIEV_HIR_*`, `BRIEV_CAST_*`, `BRIEV_ACCEL_*`,
  `BRIEV_RESIDENT_BLOCKERS`, `BRIEV_NARROW_DEBUG`, `BRIEV_PHASE_TIMINGS`.
  Propose one aggregator entry (e.g. `BRIEV_PROOF_CENSUS=summary|jsonl`)
  that consumes those facts/sites and writes JSONL plus a human summary.
- Corpus runner script (read-only): sweep `tests/tier1`, `lib/std`,
  integration fixtures, sample apps and synthetic fixtures; exclude
  benchmark names from the ranking. Store raw JSONL in an ignored target
  directory or the task evidence cache; the human summary may be a dated
  plan/appendix artifact.

**Verification.**
- With census off, emitted IR is byte-identical to baseline (determinism
  check).
- JSONL validates; counts reconcile with ledger summary; site totals
  report a positive floor (non-zero inspected sites per corpus tier) so an
  empty run cannot pass.
- Forced-failure controls (Rule 27): (a) disable a guard-elimination
  consumer in a scratch build → census reports `PROVEN_UNCONSUMED`;
  (b) remove a range premise on a synthetic fixture → census reports
  `MISSING_FACT` with the expected defeated term; (c) add a genuinely
  needed check → `GENUINELY_NEEDED`; (d) a deliberately empty corpus →
  harness fails the floor.
- The census must not alter optimization decisions or timing; verify with
  IR diff and focused gates.
- `cargo fmt --check`, `git diff --check`, `cargo build` no new warnings;
  unit tests for classification and deterministic ordering.

**Non-goals.** No pass behavior changes; no new facts; no benchmark
ranking; no comparator edits.

**Exit criteria.** `BRIEV_PROOF_CENSUS` produces valid, floored,
deterministic output over the corpus; forced-failure cases demonstrated;
baseline summary recorded with the top families ranked by
`PROVEN_UNCONSUMED` + `MISSING_FACT` counts and compile-time cost; the
ledger is updated with the new statuses.

**Dependencies.** None (can start immediately).

---

### PE-1 — HIR fact layer: identity, versions, domains, provenance, consumer registry

**Goal.** Turn the fragmented HIR analyses into a single typed, revision-
bound fact projection the emitter can query.

**Keyed-on.** Value/field/callable/loop/region identities from
`src/hir/ids.rs` and the stable identity surface in `src/hir/ownership.rs`.

**Scope.**
- Extend `src/hir/facts.rs` with domain views rather than replacing it in
  one step; keep `FactView`'s immutable snapshot property.
- Domains (incremental): alias/points-to/provenance; effects/purity;
  range/difference/divisibility; loop/induction/carried/reduction;
  lifetime/escape/region; predicate/partition; ownership/linearity;
  constant/closedness; device residency/version/transfer.
- Add value-version keys and an invalidation matrix (inventory §5.6).
- Add provenance: producer, premises, revision, target/config, consumer
  list; and `Defeated(term)` for failed proofs.
- Add interprocedural summary structs (effects, alias/ownership, ranges,
  termination/tail, cost) with change invalidation.
- Add a consumer registry (census/ledger): emitter records "fact F
  consumed to remove/influence obligation O" and "emitted O anyway, reason".
- Keep AST implementations as parity controls where they remain
  authoritative; flip consumers only after HIR parity and revision
  binding for the domain.

**Verification.**
- Unit/integration tests for identity/version invalidation: a write kills
  dependent range/alias facts; a call with unknown effects kills effect-
  dependent facts; a target/config change invalidates target-dependent
  facts; an alias/escape kills ownership facts.
- Forced-failure: inject a stale fact (skip invalidation) → tests must
  fail to reject an unsafe optimization; remove a producer fact → consumer
  must fall back conservatively.
- Determinism: sorted iteration, stable serialization; check with
  `BRIEV_HIR_EMIT` snapshots.
- A name-key grep gate: no fact key may be a bare identifier/type name.
- No IR change from the fact layer alone (it is a producer/registry until a
  consumer is wired, except where explicit).

**Non-goals.** Not a full HIR rewrite; not introducing a generic SMT
solver domain for everything; not changing language syntax.

**Exit criteria.** At least alias/effects and loop domains are queryable
by value/version with provenance and invalidation, tested, and documented;
`FactView` remains revision-bound; the consumer registry has a first
verified user (census or a guarded consumer toggle).

**Dependencies.** PE-0 for census feedback; can start in parallel with
PE-0's instrumentation.

---

### PE-2 — Alias, disjointness, and effect-summary consumption

**Goal.** Remove redundant state loads/stores and expose proven
independence to LLVM (vectorization, hoisting, register promotion).
Inventory F2/F3/F6/F14.

**Keyed-on.** Alias sets and effect summaries for value versions and state
fields; never field/type names.

**Scope.**
- Alias/points-to domain from ownership, storage class, field identity,
  slice extents, allocation sites, and call summaries.
- Effect summaries per callable: read/write sets over fields/locations,
  purity, unknown-escape; propagate interprocedurally and invalidate on
  change.
- Emitter consumers:
  - hoist/eliminate repeated state loads and stores when no intervening
    write/effect can reach;
  - keep state values in SSA/registers across loops (F11 interplay);
  - emit LLVM `noalias`/TBAA/metadata only from a proof (not assumptions);
  - enable loop-invariant code motion and vectorizer independence facts;
  - invalidate `briev_accel_invalidate_resident` only on actual host
    writes, not every body (with PE-8).
- Preserve `vol`/atomics/raw `Store#`/`Load#`/FFI unknown effects; no
  optimization across an unknown call or `Ptr` escape.

**Verification.**
- Synthetic fixtures: two disjoint state arrays must optimize; two
  possibly-aliased pointers must not; a call writing only field A must not
  inhibit independent field B access but must inhibit A; a `vol` access
  must not be hoisted/eliminated.
- IR A/B: fewer loads/stores, same output (interpreter oracle and native),
  at multiple bounds and non-multiples; vectorizer/`llc` evidence where
  applicable; determinism.
- Forced failure: drop one alias premise/disjointness fact → the safe
  version must leave the load; drop an effect-summary clause → must not
  delete the store.
- Exact harness link flags (`-O3 -flto -march=native`) for IR/binary claims
  (LTO lesson, AGENTS Performance Recovery Protocol).
- Baseline A/B on the locked baseline worktree
  (`../briev-compiler-baseline`, `benchmarks/BASELINE.lock`) for
  regression detection; unrelated benchmarks must not regress outside noise.

**Exit criteria.** A general alias/effect consumer is on by default;
census `PROVEN_UNCONSUMED` for alias/effect family is zero; evidence shows
removed loads/stores and/or vectorization that are explained by the facts;
no semantic regressions or unknown-call unsoundness.

**Dependencies.** PE-1 (fact domain + versioning), PE-0 (measurement).

---

### PE-3 — Canonical loop descriptor and lane-agnostic counted-map lowering

**Goal.** One loop/induction/reduction model shared by countdown, vector
and accelerator lowering; the accel CPU lane uses the same counted-map
lowering as the non-accel node.

**Keyed-on.** Structural loop facts (header/latch, induction variables,
bounds, strides, carried values, reductions, work-item map shape) — no
benchmark names, no type names.

**Scope.**
- Define/port the canonical loop descriptor from `loop_shape`,
  `loop_carried`, `density`, `coalescing`, `slp_isomorphism`,
  `tail_recursion`, `modulo_partition`, `batch_shape`, `accel`.
- Unify the facts consumed by `loop_engine` (countdown/SSA), tail-recursion
  lowering, SLP/vector-phi, and the accel dispatch wrapper.
- **Accel CPU fallback:** for an accel work-item map, the CPU lane runs the
  counted loop for the whole map per firing (and fast-forwards the
  counter), instead of calling the single-item body per reactor firing;
  hoist the verdict check and `briev_accel_invalidate_resident` to the
  batch; keep GPU dispatch semantics unchanged.
- Lane-aware claims: "folded to O(1)" is false/true per lane; add the IR
  gate asserting the CPU path has the counted loop / no per-item
  invalidate.
- Order-preserving reduction support: integer associative reductions in
  any order; FP only with an `approx`/`exact` license or order-preserving
  `sumred` (compute terms in parallel, add in original order).
- No shape matching by names/constants/op sequences; §12 gates for any
  hardware idiom accelerant still apply.

**Verification.**
- The twin control: compile an accel fixture and the same source without
  `accel`; outputs must match for multiple `(BOUND, BODYCOUNT)` geometries
  (including 0); the accel CPU lane must contain the counted loop and no
  per-item `briev_accel_invalidate_resident`; a forced-failure removing
  the map proof must prevent loop lowering; device lane tests (if
  available) or IR-level lane checks otherwise.
- Countdown/vector/SLP/tail tests with positive floors; FP reduction
  tests: exact order preserved; `approx` license required for any
  reassociation; trap/ordering tests.
- IR A/B with the harness flags; no unrelated benchmark regressions;
  determinism; compile-time budget.

**Exit criteria.** Canonical descriptor exists and is consumed by at least
the countdown loop engine and accel CPU lowering; accel CPU twin passes
and is at parity with its non-accel control; lane-aware claim gate exists;
FP order rules pinned by tests.

**Dependencies.** PE-1 (loop fact domain), PE-0; PE-8 for device/transfer
details.

---

### PE-4 — Region, lifetime, linearity, and allocation consumption

**Goal.** Make allocation/lifetime/reclamation facts drive allocation
placement and bookkeeping; remove region/loop scaffolding that a proof
shows is unnecessary.

**Keyed-on.** Escape, last-use, ownership/linearity, region nesting,
no-accumulation facts; not allocator names, types, or benchmark shapes.

**Scope.**
- Region frame placement: hoist region enter/leave out of a loop when the
  iteration has no allocation that escapes/accumulates and peak-memory
  behavior is unchanged (or covered by a memory-pressure contract).
- Allocation bookkeeping: single-allocation/intrusive tracking record or
  elide adoption when explicit `Free#`/non-escape proves reclamation
  already; avoid a second `malloc` per allocation.
- Allocation strategy choice from lifetime facts: stack/SSA, region,
  individual; last-use reclamation; process-private exit reclamation.
- Move/destination passing/copy elision from ownership/linearity facts
  where not already consumed (`destination_model`, `task_linear`).
- Keep solvency: never hoist an allocating loop into unbounded memory
  without a proof; never elide a free/reclamation that is observable.

**Verification.**
- Synthetic fixtures: loop with non-escaping temporary → frame hoisted
  outside loop; loop with an escaping/accumulating allocation → frame
  stays per iteration; explicit free on all paths → adoption elision
  permitted; one path leaks → must retain tracking.
- IR A/B: no `__briev_region_enter`/`leave` inside the proven no-alloc
  loop; one allocation instead of two where proved; output equality at
  small/non-multiple/timed bounds; peak-memory regression fixture (e.g.
  allocation in a large loop must not OOM).
- Forced failure: remove the no-accumulation fact → hoisting must not
  happen; remove the free-on-all-paths fact → adoption must remain.
- Determinism, compile-time budget.

**Exit criteria.** Region placement and adoption decisions are driven by
the lifetime facts; the observed region/reclamation overheads are
explained/removed generally; peak-memory and free-correctness tests pass;
census family shows no PROVEN_UNCONSUMED for these facts.

**Dependencies.** PE-1 (lifetime/ownership facts), PE-0.

---

### PE-5 — HIR-native ranges, differences, divisibility, and width

**Goal.** Move value-range reasoning into the HIR fact layer and consume
it in narrowing, strength reduction, bounds/zero checks, and private-state
width.

**Keyed-on.** Interval/difference/divisibility facts per value version;
non-observable private representation; target widths.

**Scope.**
- HIR range domain (interval + difference constraints + congruence/
  divisibility), contract/guard propagation, loop induction fixpoints,
  interprocedural parameter/return relations.
- Consumers: narrow private integer widths (e.g. occupancy flags),
  remove bounds checks proven in range, reduce `%`/`/` to masks/shift/
  reciprocal, remove zero-divisor guards, simplify comparisons, size
  arrays/loops from proven counts, array-size formulas over constants.
- Reconcile stale docs: rewrite/annex `narrowing-by-proof.md` to the
  actual current path; document the relation between
  `src/analysis/range.rs` and the HIR range domain.
- No narrowing where the representation is observed/pinned (type-facts
  R1–R3), no changing wrap/overflow semantics.

**Verification.**
- Range/sign/divisibility synthetic fixtures, including negative values,
  overflow boundaries, signed `%`, zero and powers of two.
- Forced failure: remove a bound premise → bounds check must reappear;
  supply a false premise shape → must not optimize.
- Representation-observation control: `::Bits`/`::StorageClass`/ABI pin
  must keep the width; `Store#`/`Load#` widths preserved.
- IR A/B for width/`idiv`/checks; multi-target (x86-64 + wasm32 where
  applicable) width checks; determinism.

**Exit criteria.** The HIR range domain is the source for at least width
narrowing and one check/strength consumer; stale docs corrected; forced
failures and cross-target checks in place.

**Dependencies.** PE-1, PE-0; benefits from PE-6 (contracts) and PE-3
(loops).

---

### PE-6 — Contract facts as optimization inputs; interprocedural summaries

**Goal.** Convert proven contracts, constructor postconditions, `hold`
laws and guards from typecheck-only obligations into reusable optimization
facts, with sound boundary rules.

**Keyed-on.** Proven pre/post/hold/constructor facts bound to
callable/value/loop identities and revisions.

**Scope.**
- Project proven contract facts into the HIR fact store with polarity:
  a precondition may be assumed by the callee's body analysis; a
  postcondition may be assumed by callers after the call; a `hold` law
  constrains any path that can make the guard true; constructor
  postconditions carry length/shape facts.
- Interprocedural propagation of range, alias/ownership, effect and
  termination facts through summaries.
- Consumers: guard/check elimination (via PE-5/PE-2), loop bounds,
  alias/region facts, specialization, capacity/length facts (Goose's
  versioned bounds lesson), `when` virtualization/lowering.
- Keep the pressure-valve rule: contracts are general semantic facts, not
  one-point pragmas; no shape-specific metadata; no prover trust without
  independent check.

**Verification.**
- Tests for polarity: precondition must not leak to callers; postcondition
  must not be assumed before the call; a failed/weaker proof yields no
  fact; a contract change invalidates consumers.
- Counterexample/disproof tests: a contract that is false or insufficient
  must not enable an optimization; traps/error order preserved.
- Synthetic interprocedural fixtures (different names/types from
  benchmarks); forced-failure removing a premise.
- IR A/B; determinism.

**Exit criteria.** At least one proven-contract family is consumed by a
general pass with evidence; polarity/invalidation enforced by tests; the
ledger records the new producer/consumer; no static-only fact is counted
as runtime evidence.

**Dependencies.** PE-1; PE-5 for range consumers; PE-4/PE-2 for effects /
ownership benefits.

---

### PE-7 — Guard and partition lowering

**Goal.** Turn predicate/partition structure into lean dispatch: consume
proven guards, factor identical sibling bodies, lower partitions to
switch/jump tables, remove dead arms/nodes.

**Keyed-on.** Predicate formulas over state, disjointness/exhaustiveness,
common discriminant, body equivalence, reachability — never node names.

**Scope.**
- Guard/predicate fact model; partition detection from `modulo_partition`,
  guards, match arms, `when` chains; common-discriminant CSE; body
  equivalence (structural/effect equivalence).
- Consumers: guard elimination (proof), identical-sibling collapse,
  switch/jump-table lowering, hoist invariant predicates, remove
  unreachable nodes/arms (via termination/reachability), match table
  lowering with F16.
- Preserve guard evaluation order, side effects, trap order, `hold` laws,
  async/sync classification (Rule 22), and per-node observable effects.
- Do not require (or rely on) a C comparator staying non-dead; benchmark
  observations remain detectors.

**Verification.**
- Synthetic partition fixtures: disjoint exhaustive cases with distinct
  bodies → switch form; identical bodies → collapse; overlapping cases →
  no collapse; side-effectful/impure guards → no reordering; Rule 22
  classification fixtures preserved.
- Forced-failure: drop disjointness → must retain tested chain; drop
  purity → must not hoist.
- IR A/B, output equality at multiple bounds; determinism.

**Exit criteria.** Partition analysis + at least switch/collapse consumer
on by default with tests and gates; census shows the partition family
consumed; no semantic/classification regressions.

**Dependencies.** PE-1 (predicate facts), PE-6 (guards/contracts),
PE-9 (claim checks), PE-0.

---

### PE-8 — Device/buffer facts, transfer legality/cost, lane equivalence

**Goal.** Make accelerator lowering proof-driven and lane-honest: one
work-item map proof lowers to a GPU dispatch and/or a CPU counted loop;
residency/version/transfer costs are facts; the fallback is complete and
cost-aware.

**Keyed-on.** Work-item map shape, per-buffer location/version/authority,
transfer route legality/cost, target launch/bandwidth/latency facts,
lane verdict.

**Scope.**
- Per-buffer facts: current location (host/device), version, dirty
  writer, last writer, authority; reconcile before pack/unpack; replace
  coarse global invalidation where per-buffer knowledge suffices
  (Vx-inspired). Preserve current resident-verdict soundness until the
  per-buffer proof exists.
- Transfer legality & cost: target-scoped routes, bandwidth/latency,
  launch threshold, batching; cost chooses among legal routes. No
  benchmark-named strategy.
- Lane lowering: the counted-map CPU loop (PE-3) and GPU dispatch from the
  same map facts; hoist verdict/probe/invalidate to batch scope; lane-
  equivalence test; explicit lane disclosure in compile reports
  (`BRIEV_ACCEL_VERBOSE`/verdict).
- Failure paths: zero work, unavailable device, device error, host write
  after launch, partial updates, concurrent users, cleanup.

**Verification.**
- CPU-lane and non-accel twin output equality across geometries; IR
  assertions (counted loop present, no per-item invalidate, batch-scoped
  gate); GPU lane skipped in unit tests when unavailable with an explicit
  UNAVAILABLE, never a fake PASS (bridge honesty lesson).
- Per-buffer version tests: host write invalidates only affected buffer;
  device write followed by host read reconciles; stale staging cannot
  overwrite newer device data; concurrent/cleanup tests.
- Forced-failure: drop version fact → must conservatively invalidate;
  drop map independence → must not dispatch/loop-coalesce.
- Cost-model unit tests with target config fixtures; no benchmark names.

**Exit criteria.** Per-buffer facts and lane-aware lowering exist with
tests; CPU fallback parity with the non-accel control; transfer cost model
is target-config driven; no unsound residency shortcuts; lane disclosure
in reports.

**Dependencies.** PE-1, PE-3, PE-0.

---

### PE-9 — Prove-and-report, claim gates, and worklist automation

**Goal.** Make proof consumption continuous and visible: census summaries,
ledger counts, per-pass claim checks, CI truthful reporting, and a worklist
that stays benchmark-independent.

**Keyed-on.** Facts/claims/sites; not benchmark names.

**Scope.**
- Golden tests that every compiler `info:`/warning claim that asserts a
  transformation (e.g. "folded to O(1)", "dispatched via countdown loop",
  "bounds check eliminated", "vectorized", "inlined", "region hoisted")
  has an independent IR assertion with a positive floor and a forced-failure
  variant. A silent claim is a bug.
- Reporting: `BRIEV_PROOF_CENSUS` summary with counts by family/site kind,
  `PROVEN_UNCONSUMED`, `MISSING_FACT` + defeated terms, `GENUINELY_NEEDED`,
  compile-time cost; machine-readable output for CI; no benchmark ranking.
- Worklist generation: prioritize by (frequency × generality × estimated
  cost) with family and defeated-term classes, never benchmark identity.
- Ledger v2: per-family producer/consumer/evidence/status rows kept current;
  `NONE` rows with reasons; unused facts flagged in dev mode.
- Claim gates for lanes and targets (e.g. CPU/GPU), plus negative controls
  that remove a required premise and expect a reported deficit.
- Documentation loop: update the inventory status tables and the ledger as
  families land; add dated amendments (never rewrite dated history).

**Verification.**
- Every gate reports a positive floor and fails on a forced violation; an
  empty corpus fails.
- CI/dashboard smoke on tier1+stdlib+apps; the report must not mention
  benchmark names in ranking output.
- Determinism of reports (sorted output; no HashMap-order dependence).

**Exit criteria.** Claims are independently checked; the census/ledger is
part of the normal dev loop; worklist generation is automatic and
benchmark-independent; documentation is current.

**Dependencies.** PE-0; runs continuously with all packages.

---

## Sequencing and parallelization

| Batch | Packages | Why |
|---|---|---|
| 0 (start now) | PE-0 (census) | Produces the measured worklist and the classification vocabulary; no IR change |
| 1 (parallel) | PE-1 (fact layer), PE-3 (loop descriptor skeleton), PE-5 (range domain skeleton), PE-6 (contract facts) | Fact domains and producers; independent files/interfaces, can be split across parallel workers |
| 2 | PE-2 (alias/effects consumer), PE-3 (accel/vector/tail consumers), PE-4 (region/allocation), PE-7 (guards/partitions), PE-8 (device/buffer) | Consumers keyed on PE-1 facts; can run concurrently once interfaces are fixed |
| Continuous | PE-9 (reporting/gates) | Every batch closes with claim checks and ledger updates |

Dependency sketch:

```
PE-0 ──► (worklist + classification)
PE-1 ──► PE-2 ──► (alias/effects consumers)
   ├───► PE-3 ──► PE-8
   ├───► PE-4
   ├───► PE-5 ──► PE-6
   ├───► PE-6
   └───► PE-7
PE-9 ◄── all (claim gates, census, ledger)
```

Ordering rule: a consumer package may not land before its fact producer has
a revision-bound HIR test; a fact producer may land before consumers only
if the ledger records `NONE`/`PENDING` and the fact is observable in a
report.

## Verification and acceptance (programme-wide)

For every commit/batch, follow AGENTS' per-commit checklist and the
Performance Recovery Protocol:

- `cargo fmt --all -- --check`; `git diff --check`; no new `cargo build`
  warnings; `bash scripts/gate.sh quick`; complementary conformance
  selection; `praetor validate --warn --target <changed dir>`; tests for
  every new match arm/pass; update architecture docs in the same commit.
- **IR A/B before/after** on the actual generated `.ll`/binary with the
  harness's exact flags (`-O3 -flto -march=native -ffp-contract=off
  -fdata-sections -ffunction-sections -Wl,--gc-sections`), not raw `llc`,
  due to the LTO lesson.
- **Known-baseline regression check**: use the locked baseline worktree
  (`../briev-compiler-baseline`, `benchmarks/BASELINE.lock`) for
  controlled before/after; never excuse a regression as noise without the
  experiment.
- **Gates**: positive floor + forced-failure control (Rule 27); a new gate
  ships in the same commit as its disproof; an empty result never passes.
- **Determinism**: sorted HashMap iteration and stable JSON/HIR rendering;
  `ll_determinism_check.sh --quick` (or the current determinism gate).
- **Cross-target**: wasm32/i686/other supported targets where the fact
  affects width/ABI/alignment; no target defaults silently used.
- **Semantics**: interpreter vs native parity; traps/error order; `vol`,
  atomics, `seq`, `hold`, Rule 22; FP width/order; peak-memory cases.
- **Performance accounting**: record census delta (obligations, consumed
  proofs, defeated terms) *and* IR/asm evidence; a timing win with no
  proof/consumer explanation is not an outcome; unrelated rows must not
  regress materially.
- **No benchmark-shaped code**: review checklist: no benchmark/fixture
  names, no identifier/type-name matching, no magic constants from a
  program, no op-sequence/algorithm shapes; pass fires on structural
  facts; synthetic fixture with different names exercises it.

## Documentation to update as work lands

- [`docs/architecture/proof-efficiency-inventory.md`](../architecture/proof-efficiency-inventory.md) — status per family, measured census numbers, dated amendments; never rewrite history.
- [`docs/plans/2026-10-26-proof-consumption-ledger.md`](../plans/2026-10-26-proof-consumption-ledger.md) — ledger rows as families land (plan is dated; append a new dated ledger artefact/amendment rather than silently rewriting the historical record).
- `docs/architecture/backend-contracts.md` — fact/provenance/revision contracts and emitter queries.
- `docs/architecture/derivation-not-recognition.md` — only if a new general fact/transform needs a §12 gate (prefer general derivation; idiom accelerants need the five gates).
- `docs/architecture/optimization-prior-art.md` — dated addendum when new evidence changes prior-art mapping.
- `docs/architecture/type-facts.md` / `narrowing-by-proof.md` / `effect-shape-selection.md` — correct stale paths and record the new fact-layer relationship when touched.
- `docs/architecture/optimization-pipeline.md` — update pass order and fact inputs when consumers land.

## Risks and mitigations

| Risk | Mitigation |
|---|---|
| HIR is mid-migration; many modules are AST-mirrored | Incremental fact views, parity controls per domain, flip consumers only after parity; no big-bang rewrite |
| Fact explosion / compile-time growth | Census-driven priority (only families with measured obligations); domain budgets; incremental summaries; measure with `BRIEV_PHASE_TIMINGS` |
| Unsound invalidation / stale facts | Value versions + revision-bound snapshots; forced-failure tests that remove premises; independent claim checks (Rattle discipline); verify IR, not flags |
| LLVM does not use emitted facts | Verify the emitted IR actually changes and the final linked binary reflects it (LTO lesson); A/B on real generated IR |
| Cost model becomes benchmark tuning | Separate hard facts from cost facts; target config only; no benchmark names in passes or rankings; documented cost facts |
| Peak-memory / reclamation behavior changes | No-accumulation and escape proofs before hoisting/elision; peak-memory fixture; explicit memory-pressure contracts where relevant |
| FP semantics drift | No fast-math; precision/order licenses; exact-order `sumred`; tests with NaNs/zeros/rounding |
| Concurrency semantics drift | Rule 22 classification; ordering/race proofs before retiring sync/waits; never infer simultaneous firing |
| Scope creep into benchmark comparators | Benchmark validity remains separate; only record comparator findings; compiler changes stay general |
| Gate vacuity | Positive floors + forced-failure in the same commit (Rule 27); independent census counts; no empty-input pass |
| Compiler self-hosting/expressiveness drift | Keep facts/tranformations expressible in Briev where relevant (capability frontier's expressiveness closure); no compiler-only technique that the language cannot express |

## Alternatives rejected

- **Benchmark-driven tuning / special-case passes** — violates Rules 2, 15, 23, 24 and the proof-vs-shape test; rejected.
- **Adding speed pragmas/strategy keywords** — a keyword must encode observable behavior; speed-only keywords are pragmas (Golden Rule 2); rejected.
- **Using UB/`assume`/fast-math to match C** — violates the core doctrine and correctness; rejected.
- **Relying on LLVM auto-optimization without facts** — LLVM cannot invent whole-program ownership/contracts/loop facts; rejected as the primary strategy (LLVM remains the backend consumer).
- **Porting Goose/Vx/Rattle/Plush code or syntax** — we adopt mechanisms and tests; no upstream code is incorporated; licenses/attribution retained in prior-art doc.
- **A single monolithic HIR rewrite** — high risk, delays evidence; rejected in favor of domain-by-domain fact views with parity gates.
- **Reporting benchmark ratios as the success metric** — ratios are observations; success is measured by proof-deficit reduction with evidence.

## Open decisions (recommended defaults)

1. **Fact-store shape:** extend `src/hir/facts.rs` with per-domain immutable
   views (default) vs a new central store crate/module. Recommend extending
   `facts.rs`/`FactView`, introducing domain modules as views; avoid a
   second identity system.
2. **First consumer order:** alias/effects (PE-2) + loop descriptor (PE-3)
   in parallel after PE-1's identity/version skeleton; ranges (PE-5) and
   contracts (PE-6) next. Default: yes.
3. **Census output name/location:** env `BRIEV_PROOF_CENSUS=summary|jsonl`;
   raw output in an ignored target dir or the task evidence cache; summary
   stored as a dated plan/appendix artifact. Default: yes.
4. **LLVM metadata vs Briev IR rewrites:** prefer emitting standard LLVM
   facts/attributes/metadata and letting LLVM consume them where sound;
   use Briev passes for transformations LLVM cannot derive without the
   facts (e.g. prefix-free region placement, lane choice). Default: yes.
5. **First census corpus:** tier1 + stdlib + integration fixtures + small
   apps + synthetic fixtures; benchmarks excluded from ranking (allowed as
   labeled detectors only). Default: yes.
6. **Whether PE-0 also adds an opt-in JSONL schema version field:** default
   `schema: 1`; bump when fields change; tests pin it.

## Immediate next action

Start **PE-0** (census instrumentation, no IR change) and, in parallel,
**PE-1's identity/version/alias-effect skeleton** behind the existing HIR
fact view. Deliverables for the first batch:

1. Census module + emitter hooks + `BRIEV_PROOF_CENSUS=summary|jsonl` with
   deterministic output, positive floors, and the four forced-failure
   controls; a baseline census over the corpus recorded with the top
   families ranked (not by benchmark name).
2. Fact-layer interface for value/field identity, versions, provenance,
   `Defeated(term)`, and a consumer registry, with invalidation tests.
3. A short dated addendum to the inventory with the census baseline and
   the first worklist; update the ledger with `NONE`/`PENDING` rows for the
   fact families not yet consumed.

## Change history

- 2026-12-24T10:26:21+01:00 — Plan created from the 2026-12-24 proof-efficiency inventory and the baseline evidence snapshot. No implementation has started; PE-0 is the first package.
- 2026-12-24T11:20:00+01:00 — PE-0 completed: census instrumentation, hooks, IR scan, sweep tool and tests land; see the [PE-0 plan](2026-12-24-104435-proof-census-pe0.md). PE-1 is next.
- 2026-12-24T12:00:56+01:00 — PE-1 started from baseline `34d11132b`: HIR fact-layer sidecar (`src/hir/fact_layer.rs`), typed keys/provenance/defeats, alias/ownership/range/effects/loop domains, version/revision invalidation, and the `proof_census::consume_hir_fact` consumer. Initial tests are green; full gate and reconciliation follow in [the PE-1 plan](2026-12-24-120056-hir-fact-layer-pe1.md).
- 2026-12-24T13:30:00+01:00 — PE-1 completed: sidecar fact layer with revision/value invalidation, alias/ownership/range/effects/loop domains, guarded consumer-registry/census use, and unit/census tests; quick+full gates pass (5668 passed, 24 skipped). See the [PE-1 plan](2026-12-24-120056-hir-fact-layer-pe1.md).
