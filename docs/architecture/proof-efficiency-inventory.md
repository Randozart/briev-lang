# Proof Efficiency Inventory

**Date:** 2026-12-24
**Status:** canonical inventory (living document; append amendments, do not silently rewrite history)
**Baseline:** `ecc7beb9cea2fc2a05028c38f310a7816f27ea34` (`main`, 2026-12-24)
**Programme plan:** [2026-12-24 proof-efficiency programme](../plans/2026-12-24-102621-proof-efficiency-programme.md)

This document is the single reference for the question:

> What facts can Briev establish about a program, what lean code does each
> fact license, and what must the HIR provide so the fact reaches the
> emitter?

It replaces re-deriving the same research in planning sessions. It is not a
benchmark plan. It is the proof-to-emission map behind
[`briev-capability-frontier.md`](briev-capability-frontier.md),
[`proof-vs-shape.md`](proof-vs-shape.md),
[`derivation-not-recognition.md`](derivation-not-recognition.md),
[`type-facts.md`](type-facts.md), and
[`optimization-prior-art.md`](optimization-prior-art.md).

---

## 1. The thesis: proof is Briev's optimization lever

C and C++ compilers optimize under **undefined behavior**. They may assume
signed arithmetic does not overflow, dereferences are valid, strict aliasing
holds unless `restrict`/`char*` says otherwise, and the program does not have
a data race. Those assumptions are not proofs; they are contracts the
language does not enforce. Where the assumption is false, the optimizer
produces miscompiled code.

Briev rejects that lever. Its programs may rely only on what the compiler
can **prove** from the program's own semantics: types, contracts,
ownership, lifetimes, loop structure, effects, partition predicates,
closedness, and strategy/metadata constraints. The [capability
frontier](briev-capability-frontier.md) states the contrast explicitly; the
[proof-consumption ledger](../plans/2026-10-26-proof-consumption-ledger.md)
makes it operational: *a proof that no codegen consumer uses is a missing
optimization, not a completed one.*

### 1.1 Where Briev can actually beat C

Briev can match C where C's UB assumptions coincide with facts Briev can
prove. It can beat C where the useful fact is one C has no language-level
way to express or retain:

| Fact class | C's position | Briev's position |
|---|---|---|
| Whole-program aliasing / disjointness | Must infer or trust `restrict`/strict aliasing | Can derive from ownership, storage class, field/state identity, and effect summaries |
| Contracts and invariants | Absent; checks are hand-written and opaque | `[pre][post]`, constructor facts, `hold` laws; the proof engine can discharge and reuse them |
| Ownership / linearity / uniqueness | Absent | Ownership algebra, `owned`/`borrowed`, linear task/handle facts, destination ownership |
| Lifetime/region nesting | Manual `malloc`/`free`; allocator knows nothing | Reclamation facts, region nesting, escape/last-use analysis; can choose stack/region/individual allocation per value |
| Loop facts | Derivable only from UB assumptions or hand-inserted pragmas | Structured loops + induction/contract facts: trip counts, no-wrap, strides, recurrence distances, reductions |
| FP reassociation order | `-ffast-math` or hand-written intrinsics | Can compute independent terms in parallel and accumulate in original order when the proof licenses the independence (Goose's `sumred` idea) |
| Layout freedom | Layout is fixed by declarations/ABI | [No canonical layout](../../spec/SPEC.md#21-types-have-no-canonical-layout): layout can be chosen from proven access patterns unless a `spec`/ABI pins it |
| Reactive guard topology | No language-level model | Guards/predicates over state, write sets, disjointness, exhaustiveness, async/sync classification |
| Device/parallel work-item maps | Explicit kernels; host/device fallback is manual | `accel` proof of work-item independence; one proof can license both a dispatch and a CPU counted loop |
| Compile-time closedness | LTO/inlining only; no closedness notion | Constants, compile-time evaluation, specialization, monomorphization, `comptime`/macro expansion |

Honest limits: LLVM is a mature optimizer, and C's UB assumptions often
coincide with real program behavior. "More proof" wins only when

1. the fact is **established** (producer),
2. the fact is **attached to a value/version/region/callable** so it
   survives lowering, and
3. a pass **consumes** it to remove an emitted obligation or choose a
   leaner legal form.

A proof with no consumer changes no instruction. This is why the
proof-consumption ledger exists and why a proof-deficit census is the first
work package of the programme.

### 1.2 Two questions for every emitted instruction

For every guard branch, bounds check, overflow/division check, load, store,
allocation, free, adoption record, spill, copy, fence, atomic, dispatch,
transfer, or loop shape the backend emits:

1. **What observable behavior of the program would break if this
   instruction were removed or hoisted?**
2. **Can a proof fact established in the HIR rule out that breaking
   behavior?**

If the answer to (2) is yes and the fact already exists, the emitted
obligation is a **missing consumer** (a compiler bug against the default).
If the fact does not exist but a producer could establish it, the missing
fact is a **proof-family gap**. If the fact is genuinely not provable and
the instruction is required, it is **genuinely needed** and stays.

### 1.3 A note on historical parity

Several benchmark rows that reached ~1.0x in earlier measurements were later
found (2026-12-23/24 benchmark-validity work) to compare against weaker or
wrong comparators: a C reference whose allocation/store work was optimized
away, a C switch whose empty cases Clang deleted, a different table capacity,
an unobserved buffer, or a `BOUND`-ignoring workload. The 2026-12-24
re-baseline (`benchmarks/results/2026-12-24-runtime-rebaseline.md`) is 21
Briev wins / 17 C wins over 38 timed rows. Some of the distance from the old
"1.0x" picture is repaired measurement, not a new compiler regression. That
is exactly why the programme is driven by *emitted proof deficits* and not
by restoring old ratios. Benchmarks remain useful **detectors**: they
surface a program shape where a general proof consumer is absent.

---

## 2. What counts as a proof fact

### 2.1 Vocabulary

| Term | Meaning |
|---|---|
| **Fact** | A proposition established for the current program revision, e.g. "index `i` is in `[0, len)` for this value version", "these two state columns do not overlap", "this allocation does not escape its region", "this loop's counter is nonnegative and does not wrap" |
| **Obligation** | A runtime check/structure the emitter would otherwise emit to preserve semantics |
| **Producer** | The analysis/proof/type/contract mechanism that establishes the fact |
| **Consumer** | The pass/emitter rule that removes, moves, narrows, or licenses a transformation using the fact |
| **Evidence** | IR/assembly delta, removed branch/load/check, or an explicit `NONE` record explaining why no runtime effect exists |
| **Defeated term** | When a proof attempt fails, the specific premise/value that blocked it (the "prove-and-report" doctrine) |
| **Revision / version** | Facts are bound to the exact program revision, target, and config; value facts also bind to the specific value version, not a name |
| **Pinned constraint** | A user/ABI declaration that narrows legal behavior (`spec`, `vol`, `seq`, `atomic`, `pack`/`union`, ABI rows). Constraints are not speed levers |
| **Cost fact** | A target/config/measurement estimate used to *choose among legal* transformations (inline cost, FP register count, launch threshold). Not a proof |

### 2.2 Hard facts, constraints, and cost facts are distinct

- **Hard facts** may justify semantic transformations: deleting a guard,
  hoisting a load, vectorizing a loop, eliding an allocation, narrowing a
  type, choosing a layout. They must be sound for every program that
  satisfies the language's observable semantics.
- **Pinned constraints** must never be overridden; they only reduce the
  legal set. A strategy keyword that changes only speed is a pragma and is
  rejected (Golden Rule 2; [capability
  frontier](briev-capability-frontier.md)).
- **Cost facts** select among transformations already licensed by hard
  facts. They live in target config/cost models and must not pretend to be
  proofs. Examples: `config/targets.dbvl` (`float_registers`,
  `fp_reserved_temps`), inline cost, accelerator launch thresholds, GPU
  scheduling cost, effect-shape selection.

### 2.3 Fact lifecycle

```
producer ──► fact (keyed by value/field/callable/loop/region/site,
                   with premises, revision, target, config)
              │
              ├─► consumer: transformation / emission decision
              │      └─► evidence: IR delta / removed obligation / NONE
              │
              └─► attempted use with unmet premise
                     └─► defeated term (named, reported)
```

Invalidation is part of the fact, not an afterthought: a write to a place,
a call with unknown effects, an alias, a branch join, a changed binding, a
changed contract, a changed target/config, or a changed type/representation
may invalidate dependent facts. Facts must never be cached by name alone
(Golden Rule 26: emission facts travel with the value).

### 2.4 The proof-consumption ledger

The ledger's rule stands: every proof family must name (a) what the fact
is, (b) its producer, (c) its codegen consumer, and (d) the runtime
evidence or an explicit `NONE`. The current recorded status (2026-10-26
snapshot) is:

- **guard → guard elimination**: DONE (176 proven / 176 lowered on the
  recorded app; no `guard.then`/`llvm.trap` left).
- **loop range / counter bounds, constructor postconditions, constant
  folding, difference/linear facts**: PARTIAL (they indirectly discharge
  guards; not yet driving loop optimization/hoisting/vectorization).
- **contract preconditions, accessor bounds, `check` assertions**:
  `NONE (static)` — discharged at typecheck; no runtime check is emitted.
- **alias/lifetime/independence facts**: OPEN — the family that unlocks
  vectorization, hoisting, and reload removal.

The programme inherits this ledger and expands it into the fact-layer
design in §5.

---

## 3. Proof family catalogue

Each family below is a first-class candidate for the proof-deficit census.
"Status" describes the machinery visible at baseline `ecc7beb9c`; treat it
as a snapshot, not a guarantee.

### F1 — Value ranges, difference constraints, divisibility

**Fact shape.** `v ∈ [lo, hi]`; `lo ≤ v`; `a - b ≤ c`; `v ≡ r (mod k)`;
`v ≠ 0`; `v` fits in `n` bits; `v ≥ 0`.

**Producers.** Literals; arithmetic range propagation; contract
preconditions (`x > 0`, `x < 1000`, conjunctions); `when` guards; bitwise
masks; loop induction; constructor length facts; difference-constraint
closure; divisibility from masks and recurrences; constant table.

**What it licenses.**
- Narrow integer representation to the smallest proven width (`i8`/`i16`/`i32`/`i64`), eliminating widened arithmetic and reducing memory/bandwidth.
- Strength-reduce `% k` / `/ k` (masks for powers of two; multiply-shift for constants; avoid `idiv` when no signed/unknown divisor).
- Remove zero-divisor checks and negative-modulo normalization when the sign/range is proven.
- Prove termination and structural recursion bounds; size loops/unrolls/arrays; remove bounds checks when the index is proven in `[0, len)`.
- Collapse branches whose condition is proven constant under the current path.
- Bound shift counts, tag values, occupancy bytes, enum discriminants, and region sizes.

**Consumers today/needed.** LLVM reduces `srem x, 256` when the constant is
visible (observed on `queue_drain`: zero `idiv` in the linked binary), and
LLVM consumes bounds facts when they reach SSA. Briev needs HIR-level
range/difference facts to reach the emitter *before* LLVM so type/width,
guard, and access decisions use them. `src/analysis/range.rs` is an
AST parameter-range pass carried in `AnalysisResults` (`src/backend/mod.rs`);
no consumer beyond that field was found in this review, and there is no
`src/hir/range.rs` at this baseline. The 2026-07-25
[`narrowing-by-proof.md`](narrowing-by-proof.md) still names a removed
`src/optimizer/narrow_int.rs`; that document is stale and must be treated
as design intent, not current architecture.

**HIR gap.** No HIR-native interval/difference/divisibility domain; no
interprocedural range summaries; no value-version keying; no loop fixpoint
facts exposed to emission.

**Invalidation.** Any write to a source value, unknown call, alias, branch
join that widens the union, or changed contract; narrowing only valid when
the representation is not observed/pinned.

**Evidence & gates.** IR type width, absence of `srem/sdiv/idiv`, removed
comparison/branch, reduced `sizeof`/stride; tests for overflow/wrap and
negative values; forced-failure control removing a range premise.

**Status (2026-12-24).** The AST parameter-range pass remains the parity
reference at `src/analysis/range.rs`. The HIR-native range-domain skeleton now
lives at `src/hir/range.rs` and is stored per `ValueVersion` in
`HirFactLayer::ranges`: inclusive intervals, difference constraints relative
to other value versions, and divisibility/congruence, with checked
overflow boundaries and wrapping-safe power-of-two congruences. Transaction
precondition bounds have a parity control against the AST pass. No codegen
consumer uses the domain yet; bounds-check elision, division/remainder
strength reduction, private-width narrowing, and array-size formulas remain
PENDING in the proof-consumption ledger.

**Status (2026-12-26).** All four PE-5 slices now have consumers: C1 guard
elision (`range_guard_elision`), C2 division/remainder strength
(`src/backend/llvm/divrem.rs`), C3 private scalar-slot width
(`src/backend/llvm/width_narrow.rs`), and C4 array-size formulas (the pipeline
extent resolver). C3 narrows only private scalar **storage slots** whose
producer-generation range union is fully proven; parameters, returns, state
slots, raw-access/address observations, `::StorageClass`, modifier pins, and
loop-carried joins fail closed. The SSA value-width narrowing described in the
historical design remains unimplemented. On the acyclic `branch_param2`
fixture the emitted IR narrows `alloca i64` to `alloca i8` (with `trunc`/`sext`
seams), but `clang -O3` assembly is byte-identical: SROA promotes and re-widens
the slot. The performance hypothesis for storage-only narrowing is therefore
refuted on optimized code; the consumer remains a sound proof-consumption
baseline and IR-level evidence that the range facts reach codegen.

### F2 — Arithmetic and algebraic facts (overflow, signs, FP width, order)

**Fact shape.** "This `Int` operation cannot overflow/wrap"; "this value is
nonnegative"; "this float has at least N precision bits"; "these terms are
independent, and adding them in original order is permitted"; "this
identity/strength reduction preserves bits"; "no trap can occur here".

**Producers.** Type widths (`Int32`, `Float32`, `Half`, `Double`);
contracts and ranges; arithmetic monotonicity/interval analysis; FP format
facts (`minbits`/`maxbits`); no-fast-math semantics (order is preserved);
`when`/`hold` invariants; closed constants.

**What it licenses.** Remove overflow checks and widen/narrow decisions;
enable algebraic rewrites only where they preserve exact results; emit
`nsw`/`nuw` only as a *proof projection*, never as an assumption; use
hardware sqrt/multiply/shift forms; perform reduction-independent FP term
computation while adding results in original order (Goose `sumred`); choose
wider/narrower intermediates.

**Critical rule.** Briev does not use `-ffast-math`. FP reassociation is
licensed only by a proof or by an explicit `approx`/`exact` contract
(`derivation-not-recognition.md` §12). Integer `nsw`/`nuw` flags may be
emitted only from a fact that the operation cannot wrap; they are not free
assumptions.

**Consumers today/needed.** LLVM consumes widths/flags; Briev must emit the
facts as SSA/attributes or rewrite IR. Overflow-check removal is currently
only as good as the HIR facts that reach it.

**HIR gap.** `Float` precision facts live in type metadata; arithmetic
no-overflow/divisibility proofs are not a HIR fact projection; the
"closedness" of constants is not uniformly tracked by value version.

**Invalidation.** Any change to operand range/sign, FP mode/contract, or
type width.

**Status.** Type widths and contract ranges exist; a general arithmetic
fact domain and its consumers are missing.

### F3 — Aliasing, disjointness, points-to, provenance

**Fact shape.** "These two accesses cannot overlap"; "this pointer points
into this allocation/slice"; "this store does not alias this load"; "this
value is derived from that provenance"; "these two state columns are
disjoint."

**Producers.** Distinct state-field identities; typed storage classes;
ownership/borrow facts; slice extents; pointer provenance from allocation
and casts; `Ptr` type and address-space facts; effect summaries; separation
of local/stack/arena/owned storage; `spec`/ABI constraints.

**What it licenses.** Remove redundant loads/stores and reloads of loop
invariants; keep state in registers across iterations; emit `noalias`/
TBAA-like metadata *from proof*; vectorize and reorder independent memory
operations; hoist loads out of loops; coalesce adjacent accesses; choose
SoA vs AoS (with F11); eliminate alias checks.

**Consumers today/needed.** LLVM's alias analysis is strong when it has
`noalias`, disjoint GEPs, or local/scoped allocas. Briev must attach
disjointness to values/fields and emit the metadata/LLVM attributes. The
2026-12-24 IR showed the cost of missing this: e.g. 354 loads / 31 stores
in `nbody_sqrt_idio`'s txn (`txn_simulate`), 53 loads / 7 stores in the
single-body accel CPU txn, and repeated loads of the state counter `i`
between stores.

**HIR gap.** Ownership/destination modules exist (`ownership`,
`boundary_ownership`, `destination_ownership`), but there is no uniform
alias/points-to projection keyed by value version that the LLVM emitter
consumes for every load/store and loop fact.

**Invalidation.** Any write through an unknown pointer, unknown call,
address-of escape, cast that loses provenance, or representation change.

**Status.** No general alias-fact consumer in HIR; highest-leverage
missing family.

### F4 — Ownership, linearity, uniqueness, capabilities

**Fact shape.** "This value has exactly one owner/consumer"; "this handle
is linear"; "this capability is exclusive"; "this pointer is unique";
"this value is never shared across workers/threads."

**Producers.** Ownership algebra (`owned`/`borrowed`/`consume`), linear
task/handle facts (`task_linear`), destination ownership, capability
protocols, single-writer state, borrow extents.

**What it licenses.** In-place mutation instead of copy; move semantics;
destination passing; eliminate copy/clone; drop reference-count or
bookkeeping; choose a single allocation instead of shared
representation; elide synchronization when exclusivity is proven (with
F12); choose destructive update (`~<-`) lowering without a copy.

**Consumers today/needed.** `destination_model`/`destination_ownership`
classify ownership; `task_linear`. The emitter can consume uniqueness to
avoid copies and to keep destination storage in place. C has no equivalent
without hand-written move semantics and conventions.

**HIR gap.** Ownership facts exist for identity surfaces; they are not yet
a uniform "uniqueness/consumption" fact consumed by every copy/mutation
decision.

**Invalidation.** Any alias, borrow, publication/escape, or sharing across
threads/workers.

**Status.** Partial; consumer reach is limited.

### F5 — Lifetime, escape, region nesting, last use, reclamation

**Fact shape.** "This allocation is used only here and cannot escape";
"this value's last use is here"; "this region is nested inside that
region"; "nothing allocated in this iteration outlives the iteration";
"this storage is process-private and reclaimable at exit"; "this value is
not read after this point."

**Producers.** Ownership/borrow extents; region analysis (`region`,
`reclamation`, `global_lifetime`); escape analysis; call effects; loop
carry/loop fact analysis; liveness/sinks.

**What it licenses.**
- Stack/SSA promotion and allocation elision.
- Choose stack vs region/arena vs individual allocation; hoist a region
  frame out of a loop when the iteration does not accumulate allocations.
- Emit reclamation at the last use (not only scope exit) and at managed
  exit when process-private storage is proven owned.
- Remove per-allocation bookkeeping when an allocation is explicitly freed
  on all paths inside its region, or place the tracking record intrusively.
- Move/copy elision (with F4) and destination passing.

**Consumers today/needed.** The reclamation emitter emits the
`__briev_region_*` protocol (`src/backend/llvm/reclamation.rs`; the runtime
helpers are emitted as internal per-module functions). The 2026-12-24 IR
shows two costs that are lifetime/region facts not yet consumed:
`bump_fill` runs `__briev_region_enter`/`__briev_region_leave` inside its
tail loop even though the iteration allocates nothing observable; `Malloc#`
under an active region calls `malloc` **and** `__briev_region_adopt`, which
allocates a 16-byte tracking record (two `malloc` calls per node in
`linked_list`), and `__briev_region_free` walks the active frame's record
list.

**HIR gap.** Region/lifetime facts exist in modules, but not as a
value-versioned "non-escaping / last-use / no-accumulation" projection that
the allocation and emitter decisions consume. Peak memory is observable
(OOM): hoisting frames requires a no-accumulation proof, not a heuristic.

**Invalidation.** Any escape/publication, unknown call receiving the
pointer, cross-thread share, or observable memory-pressure contract.

**Status.** Partial; big general lever (Goose's data-stack discipline is
the mature form).

### F6 — Effects, purity, read/write sets, commutation

**Fact shape.** "This callable writes only fields {…} and reads only {…}";
"this call is pure"; "this guard is pure and stable"; "these two
operations commute"; "this call has no observable I/O"; "this field is
written by a single writer."

**Producers.** Purity analysis; effect summaries; state write/read masks;
dependency graph; transition graph; reactor flow; `hold`/`software_hold`;
contracts; async/sync classification.

**What it licenses.** CSE/LICM, hoisting guards and loads, dead-store
elimination, reordering, loop fusion, parallel dispatch, choosing the
effect-shape (stateless vs escaped) per loop, eliding redundant
synchronization/waits, and restricting invalidations to the affected
fields.

**Consumers today/needed.** The backend uses write masks and effect shapes;
the 2026-12-21 note "effect shape escaped … 30–31 carried floats, 16 FP
budget" shows the selector is program-level in that slice (if any txn
escapes, inferred plain fields are demoted for the whole program). A
per-loop/per-field effect fact would let more loops stay stateless while a
sibling escapes, and would let the emitter avoid reloading state that no
call/effect can touch.

**HIR gap.** `purity`, `dependency_graph`, `transition_graph`,
`software_hold` exist, but a uniform, fine-grained effect summary keyed by
callable/field and consumed by load/store/guard passes is missing.

**Invalidation.** A call with unknown effect, new write to a field, changed
alias set, changed concurrency classification, or a `vol`/`atomic` pin.

**Status.** Partial; needed by nearly every other family.

### F7 — Contracts, invariants, pre/postconditions, constructor and hold laws

**Fact shape.** "`pre` holds at entry"; "`post` holds at return";
"constructor `v.len == n`"; "`hold` law: whenever guard is true, condition
holds"; "this state invariant holds after every step"; "`when` fact on this
branch."

**Producers.** The verifier/proof engine; call gates; constructor
postconditions; `hold` laws; `check`/dialogue facts; `when` conditions;
specialization/instantiation.

**What it licenses.** Remove checks (with F1–F3), dead-branch elimination,
specialize callees with proven facts, strengthen loop invariants (trip
counts, strides, monotonicity), justify region/size/allocation, and reuse
facts at call sites. Contract facts are the programmer's *pressure valve*
for knowledge the compiler cannot infer (capability frontier §4).

**Consumers today/needed.** The ledger records contract/check proofs as
`NONE (static)` in the 2026-10-26 snapshot: they discharge at typecheck and
emit no runtime check. That is correct for checks, but it leaves facts
unused for *optimization*. They need to be projected into HIR facts and
consumed by range, alias, loop, layout, and specialization passes.

**HIR gap.** The typed HIR carries contract structure, but there is no
uniform "proven contract fact attached to the value/callee/loop" projection
with premises and revision binding. `src/hir/constructors.rs` notes "no
codegen consumes this table yet."

**Invalidation.** Any change to the contract, its premises, callable body,
type, or target; a failed proof must not yield a fact.

**Status.** Proof production exists in places; consumption is the gap.

**2026-12-26 (PE-6 first slice).** No call-result postcondition consumer has
landed. The body prover (`briev-verify`) produces verdicts only under
`--verify-bodies`/strict and its report is not carried into HIR facts.
`loop_obligations` now checks early `term` returns before and inside a loop
against the callable postcondition (`<fn>_return_prefix` /
`<fn>_return_loop`), keeps returning paths out of `_init`/`_preserve`, runs the
real prefix for `_init`, snapshots loop endpoints after that prefix, stops
re-assuming the entry precondition in `_preserve`/`_exit`, and withholds
sibling `proven` credit when any obligation is not proven. A loop-body return
is a hard violation only when bounded concrete replay reaches it; an abstract
invariant state alone is unresolved. A convergent `txn`/`node` still treats
`term` as a pass end rather than a callable return, and source convergence
gates in transactions veto loop-proof credit while preserving violations
(`BUGS.md`, 2026-12-26). The remaining boundary defects still block importing a
declared postcondition as an optimization fact: (a) a caller proof may assume a
callee postcondition without an independent discharge of the callee, and (b) a
default build compiles an invalid contract body without error. The controlled
fixtures are `tests/pe6_verify_return_coverage.rs` and
`tests/pe6_verify_loop_entry.rs`; actual producer/consumer wiring remains
blocked until the verification boundary supplies authoritative evidence.

### F8 — Loops, induction, trip counts, strides, recurrences, reductions

**Fact shape.** For a canonical loop: header/latch/exits; induction
variables (init, step, bound, direction, no-wrap); trip count; carried
values; access functions/strides; memory independence across iterations;
reductions (associative op and order license); tails and early exits;
guarded periodic blocks.

**Producers.** `loop_shape`, `loop_carried`, `density`, `coalescing`,
`slp_isomorphism`, `modulo_partition`, `tail_recursion`, `batch_shape`,
`accel` (work-item map); contracts for bounds; ownership/alias for
independence; purity for hoisting.

**What it licenses.**
- Countdown/loop normalization (LLVM-friendly loop forms; `A007` countdown),
  unrolling, vectorization, SLP/vector-phi, loop-invariant hoisting,
  unswitching, strength reduction, induction-variable simplification.
- Tail-recursion elimination and avoiding leaf frames (Goose base-case
  inliner).
- Reduction synthesis: integer associative reductions in any order; FP
  reductions only with an `approx`/`exact` license or order-preserving
  `sumred` (compute independent terms, add in original order).
- **Lane-agnostic counted-map lowering:** the same work-item-map proof
  should produce a GPU dispatch *and* a CPU counted loop; in the
  2026-12-24 experiment, the non-accel twin (`async node`) emitted the
  inner countdown loop and ran ~11–13× faster than the accel CPU fallback.
- Hoist `accel` verdict/gate/invalidate out of the per-item loop.

**Consumers today/needed.** Loop engine (countdown/SSA/reactor), vector
phi, `A007`, tail-recursion. Needed: a single loop-fact model that the
emitter consumes irrespective of whether the loop came from a plain node
or an `accel` node, with lane selection as a separate cost decision.

**HIR gap.** Loop analyses exist across several modules (mostly mirrored
from AST with "AST still authoritative until parity"; `loop_shape.rs` says
so). No unified canonical loop descriptor shared by range/alias/partitions.

**Invalidation.** Any write to an induction/carried value by an unknown
call/alias; non-canonical exits; changed bound; a loop without a proved
no-wrap fact cannot be counted/normalized.

**Status.** Strong building blocks; accel CPU fallback is a concrete
missing consumer; vectorization is limited by F2/F3.

**2026-12-26.** `LoopDescriptor::stable_residual_guard` records the source
precondition, positive literal-bound comparison and ordinary Boolean input
identities. The typed producer accepts Boolean literals and unchanged Boolean
global reads in conjunctions. This establishes local preservation against
modeled callable effects. It has no lowering consumer yet. Entry evaluation,
concurrent and external writers, address exposure, target width and completion
behavior remain required before removing any recheck. The producer declines
`beginprogram` because its flag can be retired by generated completion code.

### F9 — Guards, predicates, partitions, exhaustiveness, reachability

**Fact shape.** "Predicates `g0..gk` cover the space exactly once"; "these
guards are mutually exclusive"; "this node is unreachable"; "this branch is
dead under the contract"; "the discriminant is `count % k`"; "these two
sibling nodes have equivalent bodies"; "the match is exhaustive and its
arms are disjoint."

**Producers.** Guard analysis; `modulo_partition`; transition graph;
reachability/liveness; `when`/contracts; enum/match analysis; fixed-point
state analysis.

**What it licenses.** Consume proven guards; collapse identical sibling
nodes under disjoint partitions; lower a partition chain to a switch/jump
table; hoist invariant guard predicates; remove unreachable arms; eliminate
dead nodes; devirtualize/choose dispatch form (with F16); transform
`when` cascades into branchless forms where semantics allow.

**Consumers today/needed.** Guard elimination exists (ledger DONE for
proven assertion guards). The 2026-12-24 IR showed an 8-node scenario where
a single `srem % 8` plus an 8-branch chain remained; a partition-equivalence
consumer is missing. The comparison must not rely on a hollowed-out C
switch (see §9 evidence and the comparator-validity rule): a C arm whose
body has no observable effect is deleted by Clang, so the control must keep
both sides' work real.

**HIR gap.** No general predicate/partition formula or node-equivalence
fact; `modulo_partition` carries the shape but not a partition proof keyed
to a discriminant plus body equivalence.

**Invalidation.** A guard with a side effect or trap; a write between guard
evaluation and use; changed body equivalence; async/sync classification
(Golden Rule 22) changing firing semantics.

**Status.** Guard elimination partial; partition factoring/switch lowering
absent.

### F10 — Constants, closedness, compile-time evaluation, specialization

**Fact shape.** "This value is independent of runtime inputs"; "this
callable/expression is closed"; "this type parameter is instantiated as
`T`"; "this branch is constant after specialization"; "this `comptime`
expression terminates within budget."

**Producers.** Constant table; closedness/escape of env; `specialize`,
`dyn_concrete_sets`, `casing`; macro/comptime expansion; `--optimize-budget`;
termination/termination proofs; monomorphization.

**What it licenses.** Constant folding/precomputation; compile-time array
sizes and formulas (including `const`/`let` array sizes from formulas when
inputs are literals/constants); specialization and dead-branch elimination;
static dispatch; unrolling; choosing layout by type/value; partial
evaluation.

**Consumers today/needed.** Backend constant folding/interpreter
precomputation; `A000`/`A001`; specialization. Needed: a "closed value"
fact that lets the emitter decide what can be evaluated now rather than at
runtime, and closure across call boundaries.

**HIR gap.** `specialize`, `dyn_concrete_sets`, `casing` exist; a
general value-closedness and compile-time-evaluable fact is missing.

**Invalidation.** A runtime input (`get_env_int`, FFI), a changed config,
a changed specialization, or non-termination risk.

**Status.** Partial; array-size/formula support and closedness are visible
gaps.

### F11 — Layout, representation, alignment, access patterns

**Fact shape.** "These fields are accessed together / never together";
"this loop's stride is 1"; "this storage has `Bits`/`Alignment`";
"representation is free unless pinned"; "this `spec`/ABI pins the layout";
"access is hot/cold."

**Producers.** `type-facts` declaration/derived rules; `coalescing`,
`density`, `image_storage`, `storage_class`, `cast_paths`;
access-pattern facts from F8; target ABI config.

**What it licenses.** Field reordering, SoA vs AoS, alignment, padding,
scalar replacement (SROA), coalesced loads/stores, vector-friendly
layout, register allocation, prefetch/blocking (with cost facts), and
omitting storage entirely when unobserved. Must obey the three type-fact
rules (declared/derived/observed; observation never influences
materialization) and never infer a canonical layout for the language.

**Consumers today/needed.** The backend chooses some storage from declared
shapes; `No canonical layout` is a large unused lever. Need access-pattern
facts keyed to loop/field and consumed by layout selection and SROA.

**HIR gap.** No HIR fact that couples loop access pattern to field storage;
`type_shapes` handles declared shapes, not observed usage.

**Invalidation.** Any pinned ABI/`spec`/frame observation (`::Bytes`,
`::Bits`, `::Alignment`, `::StorageClass`); an address taken/escaping value;
a changed access pattern; internal addressing exposed.

**Status.** Architectural freedom exists; fact production/consumption is
limited.

### F12 — Concurrency, ordering, atomicity, races, write masks, scheduling

**Fact shape.** "Writes to these fields are disjoint"; "this node's write
mask is …"; "this pair may fire together" / "no read-write overlap"; "this
atomic ordering is sufficient"; "this call does not reenter"; "this wait
can be batched/deferred"; "this pair commutes"; "this reactor has a
quiescent exit / repeated state."

**Producers.** Dependency graph; write masks; transition graph; reactor
flow proofs; `spawn_pool`, `task_segments`, `channel-map`, `gpu_schedule`;
`software_hold`; `atomic` protocol; contracts.

**What it licenses.** Choose sequential vs parallel reactor; remove
redundant fences/atomics when single-threaded/ordered; batch waits; reorder
independent operations; coalesce/vectorize; drop redundant synchronization;
prove a race-free dispatch; select/verify GPU scheduling.

**Consumers today/needed.** Write masks and reactor classification exist.
A race/ordering fact that lets the emitter retire synchronization is
missing. Must respect Rule 22 (no implicit concurrency) and the language
memory model.

**HIR gap.** `transition_graph`, `task_linear`, `task_segments`,
`spawn_pool`, `channel-map` are mostly AST-mirrored inventories; no uniform
ordering/race fact reaches emission.

**Invalidation.** A new writer/reader, an unknown call, a changed
schedule/group, an escaping reference across workers, a changed memory
order.

**Status.** Partial; critical for concurrency/GPU work but must not
overreach.

### F13 — Accelerator / device: map shape, independence, residency, transfer legality and cost, lane equivalence

**Fact shape.** "This is a counted work-item map over `i ∈ [0,n)`"; "the
per-item effects are disjoint/independent"; "this buffer is resident on
device/CPU with version v"; "this transfer is legal and its cost is c";
"the CPU loop and the device kernel compute the same result"; "the device
lane is selected/available"; "this shape is below the launch threshold."

**Producers.** `accel.rs`/`hir/accel.rs` work-item map analysis;
`batch_shape`, `gpu_schedule`, `coalescing`, `density`; target GPU config;
runtime verdict/probe; per-buffer version/location tracking; cost model
(launch, transfer bandwidth/latency, work size).

**What it licenses.**
- One GPU dispatch per map on the device lane (already: the wrapper
  fast-forwards the counter).
- A counted CPU loop per map on the CPU lane (currently missing: the
  single-item `txn_<name>_cpu` is called per reactor firing; the twin
  experiment shows an 11–13× penalty).
- Hoist verdict/probe/invalidate out of per-item work (resolve once per
  batch — Plush's resolve-once; Vx's region-scoped cost).
- Per-buffer residency/version facts to avoid global invalidation and
  redundant transfers (Vx's legality/cost split; prior-art doc notes Briev's
  current whole-program resident verdict).
- Cost-based lane selection from target facts, not from benchmark shape.
- Lane-equivalence checks: same source compiles both lanes, same output.

**Consumers today/needed.** `emit_accel_dispatch_wrapper` (GPU fast-forward,
CPU single item); probe/verdict; `briev_accel_invalidate_resident` after
each CPU body. Needed: lane-agnostic counted-map lowering; batch-scoped
invalidate; per-buffer versions.

**HIR gap.** Work-item shape exists; no per-buffer location/version state,
no lane-equivalence fact, and the CPU lane does not inherit F8 loop facts.

**Invalidation.** Any host write to a device buffer (version bump), a
changed launch shape, device availability/verdict change, a non-independent
body.

**Status.** Work-item analysis exists; CPU fallback and transfer cost are
the gaps. See §8 evidence.

### F14 — Observability, sinks, liveness

**Fact shape.** "This value reaches an observable sink"; "this loop has no
observable effect"; "this store is dead"; "this buffer write is never read
again"; "this stream ends/never ends."

**Producers.** Sink analysis (`sinks`); liveness (`defn_liveness`, sinks,
`tail_calls`); FFI/observable roots (`print`, syscalls, `vol` stores, state
slots, reactor firing, `reside`); contracts/`hold`.

**What it licenses.** Dead-code/store/loop elimination; choosing whether a
write must be preserved; knowing which values may be folded; defining what
"unobservable" means for all other families (the [Observability as
Liveness](../../AGENTS.md) doctrine).

**Consumers today/needed.** Liveness/sinks feed dead-code and reclamation;
the proof-deficit census must classify every removed instruction against
this observable root.

**HIR gap.** Sink facts exist (`HirSinkFacts` in `facts.rs`); a uniform
"observable root set" shared by every elimination gate is worth
consolidating.

**Invalidation.** A new sink, a `vol`/`atomic` pin, an exported call, a
changed FFI/ABI, a changed reactor/`reside` law.

**Status.** Partial; foundational.

### F15 — Termination, tail behavior, call extent, frames

**Fact shape.** "This recursion/loop terminates"; "this call is in tail
position"; "this is a direct self-tail call"; "this frame has no escaping
locals / cannot be observed"; "this call is within the dynamic extent of
`f`."

**Producers.** `termination`, `tail_calls`, `tail_carrier`,
`tail_recursion`, `swan_song`, call-graph/contract analysis; primitive
decreasing measures.

**What it licenses.** Tail-call/loop conversion, no frame on leaf calls,
avoiding spills/saves, stack-allocation eligibility, dead-code after
non-returning calls, and safe compile-time evaluation (F10). Must preserve
traps/errors and call-order.

**Consumers today/needed.** `tail_recursion` is default emission source;
`termination`/`watchdog` are diagnostics/PORT-ONLY in places. Needed:
frame-escape facts consumed by the emitter and inliner.

**HIR gap.** Tail facts exist; a frame-escape/stack-eligibility projection
consumed by allocation and inlining is missing.

**Invalidation.** An address-of/escape of a local, a non-tail call, a
changed recursion argument, an observable frame/stack query.

**Status.** Partial.

### F16 — Types, protocols, casts, enum/tag representation, dynamic dispatch

**Fact shape.** "These protocols are cast-compatible through route R";
"this enum's representation has variants/tag layout"; "this collection's
dynamic concrete set is {…}"; "this match is exhaustive"; "this cast's
source/destination values satisfy the lane conditions."

**Producers.** Casting graph (`cast_paths`, `cast_census`, `casing`),
`type_facts`, `enum_repr`, `constructors`, `dyn_concrete_sets`,
`specialize`, `typing`, `verify`.

**What it licenses.** Remove casts/reinterpretations; choose enum/tag
layout; devirtualize/dyn-dispatch; lower exhaustive matches to tables
(with F9); select narrow representations; prove ABI/cast route validity;
choose calling convention / return ABI for small aggregates (the
`spsc_ring` `Result` sret is an example).

**Consumers today/needed.** Casting graph resolves paths; enum
representation plan is not consumed by codegen per its doc; dynamic sets
drive dispatch form. Needed: sret/small-aggregate ABI decisions from
non-escape facts and tag-check elimination.

**HIR gap.** `type_facts` capture declared shape; `cast_paths` knows
routes; a consumer-facing "aggregate return ABI / tag validity" fact is
missing.

**Invalidation.** A changed cast route/type, address-taken aggregate,
exported ABI boundary, or reflection (`::` accessor) that observes
representation.

**Status.** Partial; ABI/sret is a visible gap.

### F17 — Soft facts: cost models, target configuration, selection policies (not proofs)

**Fact shape.** Inline cost of a callable; target FP register count
(`config/targets.dbvl`: `float_registers`, `fp_reserved_temps`);
accelerator launch/transfer cost/threshold; loop/effect-shape selection
policy; register-pressure heuristics; coalescing density thresholds;
GPU tile selection.

**Role.** Choose among *already-legal* alternatives. They must never
justify an unsafe transformation; they must use target facts from config,
not benchmark names. The `effect-shape-selection` doc records a
program-level selection rule (escaped if any txn's shape says so; per-loop
refinement planned) and a target capability gate based on FP registers —
this is the model: **policy over proven-legal shapes**, with target config,
not hardcoded benchmark tuning.

**Risk.** Cost models are where benchmark-shaped tuning would creep in.
Require: input facts explicit, target config editable, cost model
documented, no benchmark identity, A/B across the corpus.

**Status.** Exists in several places (inline cost, effect shape, GPU
scheduling); not unified; must stay separated from the hard-fact store.

---

## 4. The fact-to-HIR gap summary

Across F1–F16, the same missing abstractions recur:

1. **Value identity + version** in the HIR, with facts attached to a
   version and invalidated by writes/calls/aliases; not name-keyed.
2. **A typed fact store** (one key space, immutable revision snapshot,
   `FactView`-style lifetime; not a bag of mirrored AST passes).
3. **Interprocedural summaries** (effects, ranges, aliasing, ownership,
   termination, tail, cost) so facts cross call boundaries.
4. **A canonical loop/induction descriptor** shared by range, alias,
   vectorization, layout, and accelerator lowering.
5. **A value-versioned alias/disjointness model** that reaches LLVM
   metadata/attributes.
6. **A region/lifetime/escape model** consumed by allocation and emitter
   placement decisions (with peak-memory soundness).
7. **A guard/partition/predicate formula model** with disjointness,
   exhaustiveness, discriminant and body equivalence.
8. **A device/buffer lane model**: work-item map shape, per-buffer
   residency/version/location, transfer legality and cost, lane
   equivalence.
9. **A consumer registry** (proof-consumption ledger generalized): every
   emitted obligation names its fact/consumer or is a recorded gap.
10. **Named defeated terms** on every proof failure (prove-and-report).
11. **Lane awareness**: a claim true on the GPU lane must be checked on
    the CPU lane too; "folded to O(1)" is a two-lane claim.
12. **Authority migration**: many HIR modules currently say "AST remains
    authoritative until parity". The fact layer must become the frontend
    product rather than a parallel inventory.

---

## 5. HIR fact-layer blueprint (requirements, not a final data model)

### 5.1 Identity and versioning

Existing HIR identity types (`src/hir/ids.rs`) are assigned once in source
order. Extend that discipline to facts:

- **Keys:** `ValueId`, `FieldId`, `CallableId`, `LoopId`, `RegionId`,
  `SiteId`, `BufferId` (device), `FactKey` (domain + key).
- **Value versions:** each write/def produces a new version; a fact about
  a value version is invalidated by any may-write to it. A fact about a
  declaration (e.g. "field F is never written in this loop") is held at the
  scope/effect level.
- **Revision snapshot:** facts are computed for a fixed
  `(program revision, target, config, ABI, proof premises)`. The existing
  `FactView<'a>` pattern is the seed: a view borrows the program and
  owns immutable facts; it cannot outlive the revision.

### 5.2 Domains

At minimum: interval + difference constraints + congruence/divisibility;
alias/points-to (must/may) + provenance; ownership/linearity; lifetime /
region / escape / last use; effect/purity summaries; loop/induction/trip/
stride/reduction; predicate/partition formulas; constant/closedness;
device residency/version/location; transfer legality/cost; cost facts
(separate tagged domain).

Each fact should carry: `key`, `domain`, `value`, `premises`, `producer`,
`revision`, `target/config`, `consumer list`, `defeated term` (on proof
attempt failure, for reporting).

### 5.3 Interprocedural summaries

For each callable: observable-effect summary (which field/parameter/global
locations are read/written/hidden), purity, aliasing/ownership of
parameters and returns, range relations between parameters and results,
termination, tail behavior, call-extent/error facts, and cost. Summaries
must be recomputable when a callee or contract changes (the
[incremental-compilation rules](incremental-compilation.md) already require
invalidating consumers of changed contract/alias/lifetime facts).

### 5.4 Canonical loop descriptor

A single descriptor consumed by every loop-driven consumer:

- header/latch/exits; guards/tails; pre/post conditions;
- induction variables: init, step, bound expression, direction, monotonicity,
  no-wrap fact, exact-or-bounded trip count, divisibility;
- carried values and their versions;
- memory access functions (base + affine indices + stride) and
  independence across iterations (from alias/ownership/effect facts);
- reduction candidates (operator, associativity, order license, precision);
- side-effect sites;
- device work-item map facts (if an `accel` node), with a lane-agnostic
  representation.

The loop engine, vectorizer, SLP, countdown lowering, tail-recursion
lowering, and accel wrapper all consume this descriptor. A "folded to
O(1)" claim must be emitted for a specific lane and checked for both.

### 5.5 Query and consumption API

The emitter asks for facts at decision points:

- `facts_for_value(value_version)` → ranges, alias set, ownership,
  lifetime/escape, closedness;
- `facts_for_field_state(field, loop)` → read/write/alias/effect facts;
- `facts_for_call(call_site)` → effect/alias/range/termination/tail
  summaries;
- `facts_for_loop(loop_id)` → canonical loop descriptor + independence +
  reductions;
- `facts_for_region(region)` → allocations/escape/nesting/last use;
- `facts_for_guard(guard)` → predicate relationship/partition;
- `facts_for_buffer(buffer)` → lane/location/version/transfer legality/cost.

Each query returns either facts with provenance or `Defeated(term)` /
`Unknown`. When the emitter consumes a fact, it records the consumption for
the census/ledger; when it emits an obligation anyway, it records why.

### 5.6 Invalidation matrix (sketch)

| Fact | Invalidated by |
|---|---|
| range/sign/divisibility | write to source value; unknown call; widening branch join; changed contract |
| no-overflow / FP width/order | changed operand range; changed FP mode/contract; changed type width |
| alias/disjointness | write/call through unknown pointer; address escape; provenance-losing cast; layout change |
| ownership/linearity | alias/borrow/publication; cross-worker share |
| lifetime/escape/region | escape/publication; unknown call receiving pointer; changed region nesting/accumulation |
| effect/purity | new write; unknown call; changed async/sync/atomic/`vol` classification |
| loop/induction/trip | write to IV/bound; non-canonical exit; changed bound/contract |
| guard/partition | side-effectful guard; write between evaluation/use; changed body equivalence; changed firing classification |
| constant/closedness | runtime input; changed config; changed specialization; non-termination |
| layout/representation | pinned `spec`/ABI; frame observation; address-taken/escaping; changed access pattern |
| device version/location | host write; kernel write; transfer; changed launch/verdict |

### 5.7 Authority and migration

`src/hir/facts.rs` currently projects `values`, `sinks`, `types`,
`constructors`, and `tail_calls` via `build_facts` and `FactView`. Many
other HIR modules are portable mirrors whose doc comments say the AST
remains authoritative until parity (e.g. `loop_shape.rs`, `accel.rs`,
`batch_shape.rs`, `coalescing.rs`, `density.rs`, `modulo_partition.rs`,
`gpu_schedule.rs`, `purity.rs`, `reclamation.rs`, `region.rs`, many
others). The programme should extend the fact projection family-by-family,
keeping the AST implementation as a parity control, and flip consumers
only when a family's HIR facts are authoritative and revision-tied
(existing HIR parity discipline: "Bind facts by declaration identity in
the same revision, preserve standalone proof behavior").

### 5.8 What not to put in the fact layer

- No benchmark names, identifier patterns, first-argument constants, or
  op-sequence shapes (Rules 15/23/24; §12 gates).
- No UB-derived assumptions or `nsw` flags without proof.
- No "hints" that change semantics; hints belong to constraints/cost
  config and are disclosed.
- No caches keyed by a variable name; no frozen layout read back as a
  decision input (type-facts R3).

### 5.9 PE-1 first slice — implementation record (2026-12-24)

The first revision-bound fact layer is in `src/hir/fact_layer.rs`, exposed as
a sidecar through `FactView::layer()` and the typed query methods on
`FactView`. `HirFacts`/`build_facts` remain unchanged so existing consumers
do not inherit PE-1 fields in their equality projections.

- **Revision and identity.** `RevisionId` is a schema-tagged BLAKE3 digest
  of the HIR plus `FactContext { target, config, abi }`.
  `FactKey` uses typed subjects only: `DefId`, `NodeId`, and
  `ValueVersion { HirValueKey, generation }`; `FactId` pairs the key with the
  revision, and `Display` is the stable token used by census records. A
  context or revision change rejects a `FactId` from another view. Binding
  keys are now indexed (`Let { statement, binding }`,
  `PatternBinding { pattern, binding }`, plus `Global { declaration }`), so no
  fact key is a bare identifier or type name.
- **Records and provenance.** Every record carries `FactId`,
  `FactStatus<T> = Proven(T) | Defeated(BTreeSet<DefeatTerm>) | Unknown`, and
  `FactProvenance { producer, premises, revision, target, config, abi }`.
  Defeats are typed terms (`UnknownCallAt`, `BranchJoin`, `LoopBoundWritten`,
  `RevisionMismatch`, etc.) rather than free-form strings. All maps/sets are
  `BTree*`; `HirFactLayer::stable_lines()` is the deterministic evidence
  snapshot.
- **Value generations.** Each parameter/let/foreach/pattern binding starts at
  generation 0. A write allocates a new generation; conditional, match and
  loop joins allocate a fresh unknown generation and record `BranchJoin` or
  `LoopJoin` in the range domain. Old generations remain historical records
  but fail `is_current`, and `status_of` reports a stale-value defeat.
  A `foreach` qualifies its carried bindings before the authoritative body
  walk, with a scratch transfer using the same scoped binding identities and
  write or escape effects. A body read can therefore see a loop-header
  generation even when its update is later in the source. The iteration
  expression reads the preheader and the exit separately joins the zero-trip
  path with the body. See the [auxv triage](../plans/2026-12-26-164912-auxv-range-failure-triage.md).
- **Domains landed.** `AliasStatus` is conservative (`Unique` only for a
  fresh non-escaping producer, `MayAlias` for identifier copies/pointers,
  `Unknown` otherwise). `AddrOf` marks the target generation escaped,
  defeats its range with `AddressEscape`, and records a may-alias edge;
  `AddrOf` of a non-local still poisons `may_escape`, and an unknown call
  escapes identifier arguments because it may retain/mutate them; after
  effect summaries settle, known-callee parameter writes, unknown writes and
  `may_escape` project back onto caller arguments in a second value pass.
  `OwnershipFact` records `Owned` only for fresh allocations and downgrades
  on escape or an explicit compiler-inserted `ReleaseOwned` (which moves the
  current generation to `Consumed`). `RangeFact` carries checked
  literal/negate/add/sub/mul intervals only; `EffectSummary` records reads,
  external writes, observable effects, may-escape, and unknown call sites,
  with a deterministic call-graph fixed point. A `DefId` with an unknown call
  has a `Defeated` purity query naming the call site. `LoopFact` bridges
  `transition_graph` and `loop_shape` into a `DefId`-keyed fact with
  counter/bound identities, direction, carried/written values, purity and
  swan-song flags; unresolved counter/bound, a written bound, a non-canonical
  exit, an unknown write, or an unknown call in a loop with a global bound
  produces a defeated fact. These are producers only; PE-2/PE-3 still own
  optimization consumers.
- **Consumer registry.** `ConsumerRegistry` is revision-bound and registers
  allowed `FactDomain`s per `ConsumerId`. `FactView::consume` records only a
  current, proven fact for a registered consumer; stale, unregistered,
  defeated and unknown facts never become `CONSUMED`. A caller can also record
  an explicit `EmittedAnyway` obligation with a reason. The first verified
  user is `proof_census::consume_hir_fact`: it writes schema-v1 `consumed`
  records with the canonical `FactId` token, or `missing_fact` with the
  defeated/stale reason. `BRIEV_HIR_AUDIT=1 BRIEV_HIR_FACT_AUDIT=1` drives
  the guarded binary audit path; ordinary emission is unchanged.
- **Evidence and limits.** Unit tests cover deterministic revision/context
  rejection, write/version invalidation, branch joins, address escape,
  unknown-call purity defeat, global read/write effects, loop bound-write
  defeat, and registry refusal of stale/unregistered facts; the census test
  pins the schema-v1 token path and the stale-fact `missing_fact` control.
  Still absent by design: strong alias/disjointness claims, a full range or
  ownership contract domain, target-specific width costs, and any optimizer
  consumption. Those remain PE-2 through PE-9.
- **Validation (2026-12-24).** `fact_layer` 10/10 and `proof_census` 10/10
  unit tests, Python 104/104, quick gate pass (manifest
  `target/gate-results/20261224T115454Z-c92bcf9e03ca/manifest.json`), full
  gate 5668 passed / 24 skipped, conformance selection 1 passed. The guarded
  audit on a bounded-node fixture reported 219 consumed facts (1 loop fact,
  218 effect summaries) with zero missing facts; see the [PE-1 plan](../plans/2026-12-24-120056-hir-fact-layer-pe1.md).

---

## 6. The proof-deficit census (how the worklist is derived)

The census is instrumentation, not an optimization. Its purpose is to make
the missing facts/consumers visible and ranked without looking at benchmark
names.

### 6.1 Emission sites to instrument

Classify each emitted site by obligation family:

| Site kind | Example obligation | Fact that could remove/move it |
|---|---|---|
| Guard branch / `llvm.trap` | provenance of a `when` or contract guard | F7/F9 guard/proof fact |
| Bounds/index check | slice/array access | F1 range + F3 alias + F7 contracts |
| Division/remainder | divisor nonzero / sign normalization | F1 range/divisibility + F2 arithmetic |
| Overflow/width conversion | trunc/zext/overflow check | F1/F2 |
| Load/store | operand reload; invariant load; redundant store | F3 alias + F6 effects + F5 lifetime |
| Allocation/free/adoption | malloc/region adopt/free/record | F4/F5 ownership/lifetime |
| Copy/move/destination | aggregate/tuple copy; sret slot | F4/F16 + F3 escape |
| Spill/register pressure | state carried to memory | F3/F11 + F8 |
| Fence/atomic/wait | ordering/visibility | F12 ordering/race |
| Loop structure | not vectorizable/not counted/not unrolled | F8 loop facts + F3 independence + F2 order license |
| Dispatch | guard chain, node dispatch, match | F9 partition/exhaustiveness + F16 tags |
| Transfer/launch/probe | upload/download/probe/invalidate | F13 map/version/transfer cost |

### 6.2 Record schema

For each site, emit a JSONL record with:

```
{ site_id, program, function, site_kind, obligation, origin(hir/ast loc),
  key(value/field/callable/loop/region/buffer), fact_id?,
  status: CONSUMED | PROVEN_UNCONSUMED | MISSING_FACT | GENUINELY_NEEDED | UNKNOWN,
  defeated_term?, consumer?, revision, target }
```

- `CONSUMED`: a fact was used to remove/transform this obligation; record
  the consumer.
- `PROVEN_UNCONSUMED`: a producer established the needed fact, but no
  emitter/pass consumed it (a missing consumer).
- `MISSING_FACT`: no fact; `defeated_term` names what blocked the proof.
- `GENUINELY_NEEDED`: no proof possible and the check is required.
- `UNKNOWN`: instrumentation could not classify it (counts against a floor).

### 6.3 Corpus (no benchmark targeting)

Run the census over:

1. `tests/tier1/` fixtures (including synthetic proof-complete and
   proof-defeated cases);
2. `lib/std/` (stdlib is the extension mechanism and allocation/effect
   heavy);
3. `tests/` integration fixtures;
4. sample application programs and IR skeletons;
5. benchmarks only as *unspecified detector programs*: their names do not
   enter the worklist ranking; the census aggregates by fact family /
   site kind and only later points to example programs as evidence.

### 6.4 Metrics

- **Emitted obligations per 1,000 operations** by kind and family.
- **Unconsumed proofs** (fact exists, no consumer) — the ledger debt.
- **Named defeated terms** by family — the proof-gap worklist.
- **Genuinely-needed obligations** — baseline floor; reductions here are
  true proof wins (not removals of necessary checks).
- **Proof consumption per family** (count of sites consumed / sites
  eligible).

Positive-floor controls: every report asserts a nonzero number of sites
inspected at each level; an empty/zero corpus fails. Forced-failure
controls: remove one proof/fact or disable one consumer in a scratch build
and require the census to flag the resulting obligation (Rule 27). A
gate that reports zero must also report the inspected floor.

### 6.5 Integration with existing diagnostics

Existing toggles to leverage/extend (not duplicate): `BRIEV_PROOF_LEDGER`,
`BRIEV_AUDIT_GUARDS`, `BRIEV_DIAG_LOOP`, `BRIEV_DIAG_LOOP_ENGINE`,
`BRIEV_DIAG_EFFECT`, `BRIEV_DIAG_EFFECT_CARRY`, `BRIEV_DIAG_RECLAMATION`,
`BRIEV_DIAG_INLINE`, `BRIEV_DIAG_TAIL`, `BRIEV_DIAG_PLAIN_CONTEXT`,
`BRIEV_DIAG_ENUM_TYPE`, `BRIEV_DIAG_EFFECT`, `BRIEV_HIR_EMIT`,
`BRIEV_HIR_AUDIT`, `BRIEV_HIR_COVERAGE`, `BRIEV_CAST_CENSUS`,
`BRIEV_CAST_ORIGINS`, `BRIEV_RESIDENT_BLOCKERS`, `BRIEV_NARROW_DEBUG`,
`BRIEV_PHASE_TIMINGS`, `BRIEV_ACCEL_EXPLAIN`, `BRIEV_ACCEL_VERBOSE`,
`BRIEV_ACCEL_DEVICE`, `BRIEV_PROBE_WORK`, `BRIEV_CHECKED_PROFILE`,
`BRIEV_CROSS_TARGET_CHECK`, `BRIEV_CONFORMANCE_TIMINGS`.

PE-0 proof-deficit census (2026-12-24): `BRIEV_PROOF_CENSUS`
(`summary` / `jsonl` / `both`), `BRIEV_PROOF_CENSUS_OUT`; see
[backend-contracts.md](backend-contracts.md).

**Implemented PE-0 (2026-12-24):** `BRIEV_PROOF_CENSUS=summary|jsonl|both`
(also `1`/`true`/`on` → `summary`; unset/`0`/`off`/`false` → off) drives the
per-compile census; `BRIEV_PROOF_CENSUS_OUT=<path>` writes JSONL (otherwise
JSONL lines go to stderr with a `PROOF_CENSUS_JSONL ` prefix). Summary lines
start `PROOF_CENSUS ` and end with `PROOF_CENSUS status=complete|aborted`.
Records have schema 1, kind, source (`semantic`/`ir_scan`/`structural`),
obligation, origin, key, status, optional fact/consumer/defeated_term, and
count. `module_summary` and `structural` records are liveness/observation
evidence, excluded from `obligations` totals. The ledger remains the family
summary; the census is the per-site evidence. Contract:
[backend-contracts.md](backend-contracts.md).

### 6.6 Don't measure what you can't act on

The census output is a worklist, not a dashboard for its own sake. Each
CLOSED entry must have either a consumer or an explicit `NONE` record;
each MISSING_FACT entry must name the producer/analysis that would
establish it and the soundness condition. Anything else stays in the
"genuinely needed" bucket and is not re-surveyed.

---

## 7. Proof-to-code win catalogue

Every row is a general transformation. "Required facts" are the proof
license; "C comparison" states the asymmetry or parity honestly.

| # | Transformation | Required facts | C comparison |
|---|---|---|---|
| 1 | Remove proven guard / branch | F7 proven predicate | C cannot know contracts; similar if condition is constant-folded |
| 2 | Remove bounds/index checks | F1 range + F7 contracts + F3 lengths | C needs `-fno-bounds` / UB; Briev proves |
| 3 | Strength-reduce `%`/`/`, eliminate `idiv` | F1 divisor/range; F2 sign/width | LLVM does const divisors; Briev can prove runtime constants/ranges |
| 4 | Narrow integer widths / private state | F1 range + non-observable representation (F11) | C fixed by declaration; Briev can shrink occupancy/state |
| 5 | Emit `nsw`/`nuw`/`noalias`/TBAA only from proof | F2 overflow; F3 alias/provenance | C assumes these as UB; Briev must prove — sound and potentially equal |
| 6 | Eliminate redundant state loads / stores | F3 alias + F6 effects + F5 lifetime | C's alias analysis needs `restrict`/LTO; Briev can derive |
| 7 | Keep loop state in registers / SROA | F3 alias + F5 escape + F11 layout | C can SROA proven locals; Briev can promote proven private state |
| 8 | Hoist invariant loads/guards/calls | F6 purity + F8 invariants + F3 alias | C does with alias/purity info; Briev has stronger effects/contracts |
| 9 | Vectorize a loop | F3 independence + F8 trip/stride + F2 FP order/width | C blocked by FP order/aliasing unless hand-tuned; Briev proof can license |
| 10 | SLP / vector-phi / isomorphic lanes | F8 + F11 + F3 | LLVM does SLP; Briev needs facts to expose independence |
| 11 | Unroll / strip-mine / countdown normalize | F8 trip/countdown/no-wrap (Goose stripk/countdown) | Similar if pattern visible; Briev facts make bounds explicit |
| 12 | Order-preserving `sumred` (FP terms in parallel, add in order) | F8 reduction + F2 no-trap/order license | C cannot reassociate FP without `-ffast-math`; Briev can preserve exact results |
| 13 | Tail recursion → loop; leaf frame elimination | F15 tail/termination; F5 no escaping frame | C/LLVM do TCO when provable; Briev can prove |
| 14 | Allocation elision / stack promotion | F5 escape/last-use + F4 ownership | C allocator cannot know; Briev can prove non-escape |
| 15 | Region frame hoisted out of loop | F5 no iteration accumulation/escape + peak-memory soundness | C has no automatic regions; Briev's own model can deliver Goose-like stacks |
| 16 | Remove per-allocation adoption record / use intrusive record | F5 lifetime/ownership; explicit-free proof | C malloc has no tracker; this is Briev overhead elimination |
| 17 | Move/destination passing / copy elision | F4 linearity + F5 lifetime + F16 aggregate ABI | C move is conventional; Briev can prove ownership |
| 18 | Small-aggregate return in registers (sret elimination) | F16 type/ABI + F5 non-escape + F3 | C ABI fixes sret; Briev can choose internal ABI when unobserved |
| 19 | Devirtualize / dispatch-form choice | F16 dyn concrete set + F10 closedness + F9 | C needs speculative devirt/LTO; Briev can prove sets |
| 20 | Exhaustive match → table; remove default branch | F9 exhaustiveness + F16 tags | C compiler can if switch exhaustive; Briev has match totality |
| 21 | Collapse identical sibling nodes / guard partition to switch | F9 disjoint/exhaustive + body equivalence | C switch is normal; Briev's reactive partition needs lowering |
| 22 | Remove unreachable node/arm | F9 reachability + F7/F14 | Similar if constant; Briev proof covers state machinery |
| 23 | Hoist accel gate/verdict/invalidate out of per-item loop | F13 + F6 invariant effect | Briev-specific; mirrors C hoisting invariant checks |
| 24 | CPU lane as counted work-item loop (accel fallback) | F8 loop/map + F13 lane equivalence | C runs a loop; Briev fallback must too |
| 25 | Per-buffer residency/version facts; avoid global invalidation | F13 version/location + F6 effects | Vx-style explicit transfer; C/CUDA manual |
| 26 | Drop redundant fences/atomics; batch waits | F12 ordering/race + F4 exclusivity | C11/Rust generally can't prove away atomics; Briev can when proven |
| 27 | Dead store/load/loop elimination | F14 liveness/sinks + F3/F6 | C DSE works; Briev must account for native sinks/vol/state |
| 28 | Layout selection (SoA/AoS, alignment, field order) | F11 access pattern + F3 + no pinned spec/ABI | C layout is fixed by declaration; Briev has freedom when unobserved |
| 29 | Precompute/constant-fold/partial-evaluate | F10 closedness + F15 termination + budget | C LTO can inline/fold; Briev can prove closedness |
| 30 | Compile-time array sizes from formulas | F10 constants/closedness + F1 capacity | C VLA/constexpr limitations; Briev should admit formulas over constants |
| 31 | Specialize generic callable per type/value | F16 types + F10 closedness + F7 contracts | Monomorphization per instantiation; Briev can propagate proven facts |
| 32 | Choose effect shape per loop/target | F6 effects + F8 carried values + F17 target config | Briev-specific (stateless SROA vs escaped state) |
| 33 | Retire a region/allocator choice per value | F5 nesting + F4 ownership + F17 cost | Briev's allocator model vs C malloc |
| 34 | Fold `hold`-law assignments | F7 hold law + F6 effects + F9 guard | Briev-specific |
| 35 | Lane selection from cost facts | F13 work shape + F17 launch/transfer cost | Briev-specific |

This table is a work list, not a mandate: each row is only worth building
when the census shows material emitted obligations in that family over the
corpus.

---

## 8. Prior art: Goose, Vx, Rattle, Plush (what we adopt, adapt, reject)

The full provenance and pinned links are in
[`optimization-prior-art.md`](optimization-prior-art.md). This section
records the lesson-to-Briev mapping for the proof-efficiency programme.

### 8.1 Rattle — check what a pass claims

Rattle's verification boundary starts at MIR and trusts source lowering; it
validates its own claims independently (e.g. a register-liveness checker
that checks entry reachability, successor closure, and reads before writes
against computed live sets).

**Adopt:** every pass claim is independently checked at its output; negative
controls remove a required input to prove the checker rejects it. In this
programme: a "folded to O(1)" claim must be verified per lane; a "bounds
check eliminated" claim must be verified by IR inspection, not by trusting
a flag. Ledger counts + positive floors prevent a vacuous pass.

**Reject:** treating an upstream lowering as trusted simply because it is
"the front end". Briev's own HIR lowerings (accel, loop, region, ABI) are
exactly where a claim can be true on one path and false on another (the
accel CPU lane is a worked example).

### 8.2 Goose — track the value that earned the proof; shape the loop; data stacks

- **Bounds/capacity analysis** attaches evidence to exact values/versions
  and lengths; a length fact is invalidated by growth/shrink/aliasing.
  Briev should adopt versioned identity (F1/F3) and keep the producer's
  fact tied to the consumer's actual value.
- **Loop shaping** (`optimize_loops.h`): recognizes final loop shapes after
  inlining (`stripk`, `sumred`, `countdown`) and marks restatements only
  when recorded validity facts hold (private scalar, no writes, abort
  order, fixed entry iteration count). Briev already has a countdown
  concept; the lesson is to record *why* a restatement is valid and to
  apply it to the CPU lane of an accel map.
- **Data stacks / stack invariant**: per-program/worker bump-pointer stacks
  with nested lifetimes; no GC; freeing a nested structure rewinds a
  pointer; no capacity checks emitted. This is the mature end-state of
  Briev's region/reclamation work (F5): less per-allocation bookkeeping,
  less per-iteration region scaffolding, and lifetime nesting by
  construction.
- **Base-case inliner** and **argument snapshots**: avoid leaf frames when
  arguments are bound once and guards are pure/stable; preserve contract
  checks and error order.

**Adopt:** validity facts attached to loop restatements; allocation
lifetime nesting; negative/keep tests for bounds and base-case inlining.
**Adapt:** Briev's region model can approach data-stack simplicity without
adopting Goose's syntax or its single-C-file backend.
**Reject:** copying Goose's code or imposing its language model; any
shape matcher keyed on names (Goose's loop shaper works on structure and
facts — that part is compatible with Briev's derivation doctrine).

### 8.3 Vx — separate transfer legality from transfer cost; costs are region-scoped

Vx's `repeated_transfers.rs` W1041 only applies when
`active_topology == Topology::CPU`; a loop inside a `spawn on(Topology::Gpu)`
region is explicitly excluded (`w1041_not_for_a_loop_in_a_gpu_region.vx`),
because that loop is executed as a device region, not a host loop that
copies on every pass. Vx also checks transfer *paths* and estimates
*observable cost*, and keeps memory-location/validity facts explicit.

**Adopt:** (a) transfer legality and transfer cost are separate analyses;
(b) cost analysis is scoped to the execution region/lane; (c) per-buffer
residency/location/version facts with reconciliation before pack/unpack;
(d) target facts (bandwidth/latency) choose a legal route or batching, not
a hardcoded benchmark strategy.

**Applied to the accel finding:** Briev's accel lowering moved the counted
loop into a device region conceptually, but on the CPU lane the region
became per-item host iterations that never received the host-loop lowering
or cost check. A lane-aware cost model plus region-scoped lowering would
have flagged the per-item fallback (11.44×) immediately. The prior-art
doc's note stands: Briev's resident verdict currently forces full copies
when the host touches one kernel array; per-buffer location/version is the
mature replacement, and any fallback must reconcile newer versions.

### 8.4 Plush — resolve once when identity is stable; guarded fallback on miss

Plush's field cache guards a slot by object identity and falls back on a
miss; its code generator reuses temporary registers within a function's
lifetime. The lesson for Briev:

- Resolve an invariant (type, field, callable, cap, verdict/lane) once per
  stable context; do not re-check per element/iteration.
- Use a guarded fast path with a generic fallback on mismatch. The accel
  verdict is stable after the probe; the CPU/GPU lane and resident seed
  should be resolved once per dispatch batch, not per work item.
- Keep the fallback path as a genuine path (the generic loop), not a
  half-lowered special case.

**Reject:** runtime monomorphic inline caches are not needed in a static
compiler; Briev's devirtualization should come from proven concrete sets
(F16), not speculative caches.

### 8.5 Adopt / adapt / reject summary

| Upstream mechanism | Decision | Where |
|---|---|---|
| Independent claim verification, negative controls | Adopt | census §6, per-pass IR gates |
| Versioned bounds/length facts | Adopt | F1/F3 HIR identity |
| Loop restatement validity facts (stripk/sumred/countdown) | Adopt | F8 canonical loop descriptor |
| Data-stack lifetime nesting / bump-pointer rewind | Adapt | F5 region model, allocation strategy |
| Bounds keep/elide tests | Adopt | F1/F7 gates |
| Transfer legality vs cost; region-scoped cost; GPU-loop exclusion | Adopt | F13 and cost model, lane-scoped |
| Per-buffer version/location and fallback reconciliation | Adopt | F13 |
| Resolve-once guarded fast path with fallback-on-miss | Adopt | F6/F13 hoisting of invariant verdicts |
| Object-identity inline caches in the compiler | Reject (static devirt instead) | F16 |
| Name/shape/idiom matching | Reject except §12 gates | Rules 15/23/24 |
| UB/`assume` semantics | Reject | core doctrine |

---

## 9. Soundness rules and anti-patterns

These are non-negotiable for every work package.

### 9.1 Semantics and proof discipline

1. **No UB-derived optimization.** Do not add `assume`/`nsw`/`noalias`/TBAA
   without a fact that is valid for the current value version. A wrong fact
   must cause a rejected proof, never a miscompile.
2. **Preserve observable behavior** — including traps, error order, `vol`
   accesses, atomics/memory order, `seq` ordering, output/FFI order, and
   peak-memory behavior when memory pressure is observable.
3. **A source guard stays in the program.** The optimization is consuming
   the proof in codegen, not deleting the user's guard (Rule 25).
4. **No representation assumption.** Briev has no canonical storage/layout;
   facts about layout/representation must respect [type-facts
   rules](type-facts.md): declared contracts, derived structure, and
   observed facts are different; an observation (`::Bytes`, `::Bits`,
   `::Alignment`, `::StorageClass`) must never drive materialization.
5. **Pinned constraints win.** `spec`, ABI rows, `vol`, `atomic`, `seq`,
   `pack`/`union`, `async`/`sync<g>` semantics are boundaries, not
   invariants to optimize past.
6. **No fast-math assumptions.** FP width/precision (`minbits`), NaN/zero
   behavior, and addition order are observable unless a contract/`approx`
   licenses otherwise; `sumred` preserves exact addition order.
7. **Rule 22 concurrency.** Do not infer/allow simultaneous firing; an
   unclassified eligible pair remains an error.
8. **Facts are revision- and value-version-bound.** No name-keyed caching
   (Rule 26); any premise change invalidates consumers (incremental rules).
9. **Peak memory can be observable.** Region-frame hoisting and
   allocation-elision need a non-accumulation/escape proof; do not trade
   bounded memory for unbounded memory without one.
10. **A fact with no consumer is ledger debt, not a feature.** Record
    `NONE` with a reason or add the consumer.

### 9.2 Anti-patterns

- **Benchmark-shaped optimization:** matching benchmark names, identifier
  spellings, magic constants, op sequences, or "this is softmax" (Rules
  15/23/24; [derivation-not-recognition](derivation-not-recognition.md)
  §12). Benchmark rows are detectors; the pass must fire on the structure
  in any program.
- **Keyword-for-speed:** a strategy keyword that only speeds up a
  benchmark is a pragma and rejected (Golden Rule 2; capability frontier
  §2).
- **Silent proof fallback:** a pass that misses a proof without naming the
  defeated term violates prove-and-report.
- **Gate without disproof:** a new gate/ratchet must ship with the
  experiment that makes it fail (Rule 27), plus a positive floor (a zero
  count must mean "none", not "nothing inspected").
- **Overfitting cost model:** cost numbers for one benchmark, hardcoded
  register counts not in target config, or shape thresholds not tied to a
  documented target fact.
- **Treating diagnostics as evidence:** a `info:` line is not proof of
  codegen; verify in IR/asm and on the expected lane.

---

## 10. Evidence snapshot — 2026-12-24 baseline and IR observations

This section records *what the census would have flagged* from the
benchmark-validity campaign. It is evidence of missing facts/consumers, not
a list of targets. Numbers are from the clean re-baseline
(`benchmarks/results/2026-12-24-runtime-rebaseline.md`) and the ad-hoc IR
probes of the same date (temporary scratch, removed after the session).

### 10.1 Baseline shape

- 44 rows, 38 timed: **21 Briev wins, 17 C wins, 0 unresolved**; 3
  correctness-only MATCH; `queue_drain_idio` native PASS; `bridge_glue`
  PASS; `bridge_multi` UNAVAILABLE (Node/koffi absent); host had a
  concurrent Chromium smoke loop (~1 logical CPU) so ratios are same-host
  baseline, close candidates need quiet-host A/B.
- Largest C wins: `nbody_newton_accel` 11.4370×, `arena_bump` 2.3529×,
  `spsc_ring` 2.2211×, `linked_list` 2.0221×, `nbody_sqrt_idio` 1.2549×,
  `queue_drain` 1.2276×, then a 1.00–1.08× cluster (`mandelbrot`,
  `sparse_dispatch`, `sweep_sparse`, `stack_push_pop`, `ws_frame`,
  `hash_ops_idio`, `matrix_pipeline`, `hash_ops`, `interval_step`,
  `pid_control`, `knucleotide`).

### 10.2 Observations mapped to families

| Observation (IR/binary, 2026-12-24) | Family | Fact that would remove/change it | Missing consumer |
|---|---|---|---|
| `nbody_newton_accel` 11.44×: accel wrapper `txn_step_bodies` per item; `txn_step_bodies_cpu` is a single-item body (179 IR lines, 53 loads/7 stores, no `.cm_header`); per-body verdict check + region suspend/restore + `briev_accel_invalidate_resident` call (e.g. `0x1b816` in linked binary) | F8/F13/F6 | work-item map + lane equivalence + batch-scoped verdict/invalidate | accel CPU lane never inherits the counted loop that the non-accel twin emits |
| Same source with `async accel node` → `async node`: `txn_step_bodies` gets countdown loop (`.cm_header` ×3; 137 lines, 34 loads/7 stores), runs **0.103–0.139 s** vs accel **1.46–1.47 s**; C **0.127613 s**; output `31895206` in all | F8/F13 | as above (control experiment) | same |
| `arena_bump` 2.35×: `bump_fill` tail loop `.tail_header_0` calls `__briev_region_enter`/`__briev_region_leave` every iteration though the iteration allocates no observable memory | F5/F6 | no iteration-local allocation/escape + peak-memory safety | region frame not hoisted out of the loop |
| `linked_list` 2.02×: `build_nodes` does **two `malloc`** per node (node + 16-byte `__briev_region_adopt` record); `__briev_region_free` walks the active frame’s record list before `free` | F5/F4 | explicit `Free#`/non-escape lifetime fact; allocation bookkeeping design | adoption record / record walk |
| `spsc_ring` 2.22×: `sring_pop` returns `i64` via `ptr noalias align 8 %enum_out` (sret); `is_ok$Int$Int` + `unwrap$Int$Int` calls in IR; after LTO inlined; masks via `and`; no `idiv`; acquire/monotonic/release atomics as in C | F16/F8/F5 | small-aggregate return ABI + non-escape + tag-check folding; loop inlining | sret materialization/tag branches; per-call region suspend/restore |
| `nbody_sqrt_idio` 1.25×: compile note `effect shape escaped (30 carried floats, 16 FP budget, 4 reserved); 7 inferred plain fields demoted to state`; `txn_simulate` 1204 IR lines, 354 loads/31 stores, 20 `llvm.sqrt.f32` + 20 `fdiv` (matching C) | F3/F8/F11 | alias/disjointness + state register promotion + loop/effect shape | state memory traffic / escaped effect shape |
| `queue_drain` 1.23×: IR has `srem …, 256` and `srem …, 5000000`; linked binary has **0 `idiv`** (LLVM strength-reduced both); remaining gap ~0.4 ns/iter | F1/F3/F6 | state alias/reload facts + guard/effect facts | micro state traffic / guard structure |
| `sparse_dispatch` 1.08×: one `srem % 8` (CSE’d) + 8-branch guard chain; **C reference switch is empty and Clang deletes it** (compiled C loop is count++ + periodic print) | F9/F14 + benchmark validity | disjoint/exhaustive partition + equivalent sibling bodies; C comparator must keep work | partition factoring/switch lowering; comparator repair |
| `mandelbrot` 1.08×: `with.overflow`/`llvm.trap` appear **only as declarations**, not in txn bodies; no overflow-check claim | needs A/B | range/arithmetic/state facts to test hypotheses | not yet established |
| `nbody_newton` (Briev win 0.658×) | F8/F11 | heavy loop already gets vector-phi 16/41 fields in 2 groups; effect escaped 31 floats | shows what a tight loop achieves; not a CPU-fallback model |
| `hash_ops_idio` 1.04× / `hash_ops` 1.03×: i64 occupancy vs C 1-byte; capacity N holds N inserts (rehash not reached) | F1/F11 | range/width inference for private state (occupancy) + probe alias facts | width inference |
| `ws_frame` 1.04×, `stack_push_pop` 1.05×, `matrix_pipeline` 1.03×, `interval_step`/`pid_control` 1.02×, `knucleotide` 1.001× | mostly F3/F6/F7/F8 | census must resolve, not speculation | unknown; near-noise micro gaps |

### 10.3 Reproducing the accel twin experiment

The scratch tree was removed; the procedure is deterministic:

```
# copy benchmarks/nbody_newton_accel.bv, replace `async accel node` with `async node`
BOUND=50000 BODYCOUNT=2048 brievc build <copy>.bv --out <dir> --optimize-budget 2048
BOUND=50000 BODYCOUNT=2048 <binary>
```

- Both binaries output `31895206` (identical checksum).
- The non-accel build’s `txn_step_bodies` contains the countdown loop
  (`.cm_header` ×3 across init/step) and runs 0.103–0.139 s user; the accel
  build’s CPU path runs 1.46–1.47 s; C `nbody_newton_accel_c` 0.127613 s.
- Removing `async` as well made the program fail the Rule 22 concurrency
  gate; `async` is retained as the classification.

**Lesson:** the accel proof licenses a GPU dispatch; the *same* work-item
map proof must license a CPU counted loop. "Folded to O(1)" is a lane claim.

---

## 11. Current machinery map (baseline `ecc7beb9c`)

### 11.1 HIR module inventory (grouped)

The HIR is a typed, ID-stable representation with a large set of mirrored
analyses. Many are AST-authoritative until parity; the fact layer (§5)
should unify their products rather than add more one-off queries.

- **Core/identity/rendering:** `ids`, `program`, `expr`, `stmt`, `pattern`,
  `expr_walk`, `walk`, `render`, `verify`, `stats`, `lower`, `frontend`,
  `to_ast`, `mod`.
- **Unified projection:** `facts` (`HirFacts { values, sinks, types,
  constructors, tail_calls }`, `FactView`).
- **Types/casts/enums/dispatch:** `type_facts`, `type_shapes`, `typing`,
  `cast_paths`, `cast_census`, `enum_repr`, `constructors`,
  `dyn_concrete_sets`, `casing`.
- **Ownership/lifetime/reclamation/regions:** `ownership`,
  `boundary_ownership`, `destination_model`, `destination_ownership`,
  `owned_storage`, `reclamation`, `global_lifetime`, `region`, `free_vars`,
  `software_hold`.
- **Effects/purity/state/liveness/termination:** `purity`, `sinks`,
  `storage_class`, `needs_state`, `defn_liveness`, `termination`,
  `watchdog`, `dependency_graph`.
- **Loops/shapes/vector/reductions:** `loop_shape`, `loop_carried`,
  `slp_isomorphism`, `swan_song`, `tail_calls`, `tail_carrier`,
  `tail_recursion`, `batch_shape`, `density`, `coalescing`,
  `modulo_partition`, `image_storage`, `inline_cost`.
- **Concurrency/scheduling/accel:** `transition_graph`, `task_linear`,
  `task_segments`, `spawn_pool`, `gpu_schedule`, `accel`, `web_commits`.
- **Domain:** `electronics`, `electronics_laws`.

Observed authority notes from the module docs: `accel`, `batch_shape`,
`boundary_ownership`, `casing`, `coalescing`, `coll_length`,
`density`, `dependency_graph`, `dyn_concrete_sets`, `enum_repr`,
`global_lifetime`, `gpu_schedule`, `image_storage`, `inline_cost`,
`loop_carried`, `loop_shape`, `modulo_partition`, `needs_state`, `purity`,
`reclamation`, `region`, `software_hold`, `spawn_pool`, `storage_class`,
`task_linear`, `task_segments`, `termination`, `transition_graph`,
`watchdog`, `web_commits` explicitly describe an AST fallback/oracle or
partial port. `tail_recursion` is the default emission source; `ownership`
establishes stable keys; `constructors` says no codegen consumes its table
yet. Treat these as gaps to close (with parity controls), not as proof that
a fact is already consumed.

### 11.2 Existing instrumentation (selected)

- Proof: `BRIEV_PROOF_LEDGER`, `BRIEV_AUDIT_GUARDS`, `BRIEV_CHECKED_PROFILE`,
  `BRIEV_CAST_CENSUS`, `BRIEV_CAST_ORIGINS`.
- HIR: `BRIEV_HIR_EMIT`, `BRIEV_HIR_AUDIT`, `BRIEV_HIR_COVERAGE`.
- Loop/effect/reclamation/tail/enum/plain: `BRIEV_DIAG_LOOP`,
  `BRIEV_DIAG_LOOP_ENGINE`, `BRIEV_DIAG_EFFECT`,
  `BRIEV_DIAG_EFFECT_CARRY`, `BRIEV_DIAG_RECLAMATION`, `BRIEV_DIAG_INLINE`,
  `BRIEV_DIAG_TAIL`, `BRIEV_DIAG_PLAIN_CONTEXT`, `BRIEV_DIAG_ENUM_TYPE`.
- Accel/device: `BRIEV_ACCEL_EXPLAIN`, `BRIEV_ACCEL_VERBOSE`,
  `BRIEV_ACCEL_DEVICE`, `BRIEV_ACCEL_SELF_TEST`, `BRIEV_PROBE_WORK`,
  `BRIEV_RESIDENT_BLOCKERS`.
- Timing/target: `BRIEV_PHASE_TIMINGS`, `BRIEV_CONFORMANCE_TIMINGS`,
  `BRIEV_CROSS_TARGET_CHECK`, `BRIEV_DIAG_RECLAMATION`,
  `BRIEV_NARROW_DEBUG`.

The census (§6) should aggregate these into one site-level report rather
than duplicating their logic.

### 11.3 Stale or partial architecture notes to reconcile

- [`narrowing-by-proof.md`](narrowing-by-proof.md) (2026-07-25) describes a
  `src/optimizer/narrow_int.rs` pass that is not present at `ecc7beb9c`;
  the document now carries a 2026-12-24 status annex. `src/analysis/range.rs`
  is the AST parameter-range parity reference, and `src/hir/range.rs` is the
  current HIR-native range-domain producer (skeleton; no codegen consumer
  yet). Do not cite the old optimizer path as current.
- [`effect-shape-selection.md`](effect-shape-selection.md) records a
  program-level selection; per-loop/per-field specialization is marked as a
  planned refinement (the `nbody_newton`/`nbody_sqrt_idio` compile notes
  show the escaped shape).
- [`optimization-pipeline.md`](optimization-pipeline.md) (2026-07-05/07-31)
  is a historical decision tree; frontend-driven dispatch is the current
  rule (the document says so), but verify current order in `src/analysis`
  + `src/backend/llvm/mod.rs` before using a specific strategy name.
- [`optimization-prior-art.md`](optimization-prior-art.md) has the pinned
  upstream links and the batch-15/16 adoptions; §8 above is the mapping
  for this programme.

---

## 12. Glossary

- **Defeated term:** the premise/value that caused a proof attempt to fail;
  must be named in `MISSING_FACT` records.
- **Fact version:** a fact attached to a specific value version/revision;
  invalidated by writes/aliases/effect changes.
- **Precision license:** a fact/contract permitting FP transformations
  (width, `approx`/`exact`, order-preserving `sumred`).
- **Peak-memory soundness:** the requirement that hoisting/elision not
  change observable memory-pressure behavior (e.g. bounded → unbounded
  accumulation is observable).
- **Lane:** the execution path chosen for an accel node (device or CPU).
- **Reader/writer summary:** interprocedural effect summary used by F3/F6.
- **Region:** a reclamation/lifetime scope; allocations adopted into a
  frame; frames nest.
- **Consumption:** the emitter/pass using a fact to remove or transform an
  obligation; recorded in the ledger/census.

---

## 13. References

- [Briev Capability Frontier](briev-capability-frontier.md) — prove-and-report, keyword-vs-default discovery gate, contract pressure valve, expressiveness closure.
- [Proof vs Shape](proof-vs-shape.md) — the eternal proof machinery vs temporal language shapes; existence proofs need retirement gates.
- [Derivation, not recognition](derivation-not-recognition.md) — §12 three categories and the five gates; forbidden algorithm/name matching.
- [Type facts: declared, derived, observed](type-facts.md) — no canonical layout; observation never influences materialization.
- [Effect-shape selection](effect-shape-selection.md) — target-config capability gate and loop-shape selection.
- [Optimization prior art: Rattle, Goose, Vx, Plush](optimization-prior-art.md) — pinned upstream links and 15/16 batch adoptions.
- [Reactor flow proofs](reactor-flow-proofs.md) — reachable-state evidence (quiescence, cycles, co-enabled states).
- [Narrowing by proof](narrowing-by-proof.md) — historical design intent; see §11.3 for the stale path.
- [Incremental compilation](incremental-compilation.md) — fact/premise invalidation requirements.
- [Accelerator HIR inventory](accelerator-hir-inventory.md) — accel ABI/bridge inventory and unproved conditions.
- [Proof-consumption ledger](../plans/2026-10-26-proof-consumption-ledger.md) — family → consumer → evidence discipline.
- [2026-12-24 runtime re-baseline](../../benchmarks/results/2026-12-24-runtime-rebaseline.md) — the evidence snapshot in §10.
- [2026-12-24 proof-efficiency programme](../plans/2026-12-24-102621-proof-efficiency-programme.md) — work packages and gates.
- Upstream pinned links (in prior-art doc): Goose `optimize_loops.h`, bounds `bce.h`, base-case inliner, data stacks; Vx `repeated_transfers.rs`, `transfer.rs`, W1041 GPU-region fixture; Rattle liveness checker/verification boundary; Plush field cache/codegen.

---

## Change log

- **2026-12-24 (PE-0)** — Proof-deficit census instrumentation implemented: `src/proof_census.rs`, emitter hooks (guards, traps, region frames, accel lanes, dispatch/loop observations), read-only LLVM-IR scan, `BRIEV_PROOF_CENSUS`/`BRIEV_PROOF_CENSUS_OUT`, and tests `tests/proof_census.rs`. See the [PE-0 plan](../plans/2026-12-24-104435-proof-census-pe0.md).
- **2026-12-24** — Initial canonical inventory (this document). Establishes the proof-family catalogue F1–F17, HIR fact-layer blueprint, proof-deficit census design, win catalogue, prior-art mapping, soundness rules, 2026-12-24 evidence snapshot, and machinery map. Seeded by the 2026-12-24 benchmark re-baseline and the `nbody_newton_accel` CPU-twin experiment.

### 5.10 PE-3 first loop consumer — implementation record (2026-12-24)

The canonical loop descriptor slice is in `src/hir/loop_descriptor.rs`.
`build_loop_descriptors` runs once in the frontend over the final HIR
revision's fact layer, and `AnalysisResults.loop_descriptors` carries the
result to the LLVM backend.

- **Descriptor identity and parity.** Each descriptor maps a uniquely named
  reactive transaction to its `DefId`, canonical `FactId`, `Proven` /
  `Defeated` / `Unknown` status, and a parity copy of `LoopShape`.
  `LoopDescriptor::canonical_shape()` admits the shape only when the fact is
  `Proven` and every settled field agrees: counter, bound, direction,
  counter-only-writes, purity, swan song, and carried values. A mismatch is
  reported as `loop-shape-parity-mismatch` and falls back conservatively.
- **Consumers.** Countdown-loop eligibility, multi-node internal counted-loop
  folding, and the accel CPU lane use the same descriptor whenever its fact
  and shape agree; an explicit mismatch fails closed. Non-accel loops retain
  `LoopShape` when the fact is `Defeated`/`Unknown` (the fact treats
  observable calls conservatively), while the accel CPU lane requires proven
  agreement. Countdown consumption is recorded only when the canonical
  descriptor supplied the shape, using `loop.countdown.eligibility` with the
  canonical `FactId`; the accel CPU loop records
  `accel.work_item_map.cpu_counted_loop` as `consumed` with
  `llvm.accel_cpu_counted_batch`.
- **Accel CPU batch.** A proven increasing descriptor with a resolvable bound
  makes `@txn_<name>` reset the work-item counter to zero, iterate while the
  counter is below the bound, call the single-item `@txn_<name>_cpu` body,
  stop if the body does not advance the counter, clamp the counter to the
  bound on completion (without clamping a stalled body), and invalidate the
  resident working set once after the batch. The counter uses its native storage width with sign/zero extension
  at the i64 comparison boundary; no reassociation flag is added. GPU
  dispatch is unchanged and still performs one launch. A
  `Defeated`/`Unknown` descriptor, a parity mismatch, or a non-increasing
  descriptor keeps the historical one-call CPU lane and records the typed
  defeat reason as `missing_fact`.
- **Effects prerequisite.** The fact layer now records a field/index write
  whose storage root is a known state global as `MemoryAccess::Global`
  instead of `MemoryAccess::Unknown`; pointer dereferences and local or
  parameter storage remain unknown. This lets an accel body with disjoint
  array-element writes and an independent global bound prove its loop fact,
  while a real write to the bound still produces `LoopBoundWritten`.
- **Evidence (2026-12-24).** Descriptor unit tests cover proven/parity,
  defeated unknown-effect, forced shape mismatch, missing-record
  `Unknown`, and global-array writes with a bound-write control. The proof
  census integration tests show the nbody accel CPU claims as `consumed`
  with `loop/callable/...@r...` tokens and the GPU claims as `consumed` with
  GPU-only obligations; a defeated-loop fixture keeps the single-item CPU
  call and records `missing_fact: loop-bound-written/...`. Native equality
  between `nbody_newton_accel.bv` and the identical source without `accel`
  matched at `(BOUND, BODYCOUNT)` = `(0,0)`, `(0,7)`, `(1,1)`, `(3,5)`,
  `(4,7)`, `(5,16)`, and `(50,16)`.
- **Limits.** This slice covers the counter/bound/direction/carried/effect
  facts needed by countdown and accel CPU batching. Full header/latch/stride/
  reduction/SLP/tail/coalescing fields and the GPU work-item path remain on
  their existing producers; `LoopShape` stays as the parity control until
  those consumers migrate.


### 5.11 PE-4 W1 — frame-inheriting allocations (2026-12-24)

- **Fact.** `RegionFrameFacts` is produced by the HIR reclamation solver and
  keyed by `(owner DefId, allocation NodeId)`; `ReclamationPlan.frame_elided`
  is the byte-identical AST/HIR adapter consumed by LLVM placement. The fact
  follows direct allocations, transparent non-region callees, and transfer
  results, and stops at child regions/barriers (`closed_regions` intentionally
  override that boundary). It is settled after publisher demotion and escape
  barriers, so a source revision cannot reuse a stale verdict.
- **Consumers.** Iteration-region eligibility now requires a non-empty
  frame-inheriting set; empty candidates fall back to the recursive refusal.
  LLVM emission omits the frame alloca/enter/leave for any remaining proven-
  empty owner; absent/unknown facts keep the conservative frame.
- **Evidence.** `arena_bump` at baseline `1bc0f9dd6` emitted
  `%briev.region.frame` plus an enter at `@bump_fill`'s `.tail_header_0` and
  a leave at its backedge; after the fact it emits none and no longer marks
  `bump_fill` as an iteration region. `drop_at` keeps its direct-allocation
  frame, and a forced case whose non-region callee returns an allocation
  keeps the caller frame. `linked_list` output and explicit frees are
  unchanged; native output for `arena_bump` matched the baseline at
  `BOUND=10`, `1000`, and `5,000,000`.
### 5.12 PE-4 explicit-free adoption-record consumer — implementation record (2026-12-24)

The explicit-free lifetime fact is implemented in
`src/hir/allocation_lifetime.rs` as `AllocationLifetimePlan`, keyed by the
stable HIR allocation-expression `NodeId`. It is computed once from the final
HIR (after compiler-inserted owned releases) and stored on `AnalysisResults`.

- **Fact.** Every modeled returning path either explicitly reclaims the
  allocation (direct `Free#`/owned release or a must-reclaim callee parameter)
  or proves the pointer null. Escaping stores, conditional/absent frees,
  aggregate/lambda captures, unknown calls, and unresolved constructs fail
  closed. Interprocedural parameter summaries use a greatest fixed point and
  raw-pointer field chains (direct and recursively covered fields, with cycle
  guards) so a linked-list traversal is admitted only when its fields are
  actually reclaimed.
- **Consumer.** `emit_call_hir` passes an explicit `IntrinsicSite` to the
  allocation intrinsics. Marked sites append `; briev.alloc_site=<NodeId>` to
  the exact `@malloc`; `reclamation::lower_with_allocations` leaves marked
  allocations untracked and strips the marker. `Free#` remains lowered to
  `__briev_region_free`, which falls through to `free` when no record is
  present. Unproven sites keep `__briev_region_malloc` and the 16-byte record.
- **Evidence (2026-12-24).** `tests/allocation_lifetime.rs` passes: an
  unconditional free emits one plain `@malloc` and retains
  `__briev_region_free`; a conditional skip and an escaping global store both
  keep `__briev_region_malloc`; and the `linked_list` fixture emits one
  `@malloc` in `build_nodes` (no `__briev_region_malloc`) while
  `release_nodes` retains `__briev_region_free`. Native `linked_list` output at
  `BOUND=1000` matched the C reference byte-for-byte.
- **Limits.** The slice covers explicit malloc/allocation sites only; aggregate
  element allocations, lambdas, unknown-call retention, and conditionally
  freed sites remain on the adoption-record path. No benchmark name, type name,
  or algorithm shape is matched.

### PE-3 follow-up — exact unit counter assignment

The HIR loop descriptor can carry an exact unit assignment witness keyed by
its callable, counter declaration, and assignment IDs. The producer starts
from a proven increasing descriptor and checks a typed, ordinary global
`Int` counter, a straight-line prefix of literal-initialized local integer
bindings, and one tail `counter = counter + 1` or `counter = 1 + counter`
update. An optional final bare `term` requires a literal true postcondition.
Extra writes, conditional progress, shadowing, and storage modifiers defeat
this witness even when the ordinary loop descriptor remains usable.

The witness describes the update in the HIR body. A consumer still needs
guard stability, non-wrapping induction, access bounds, and storage
visibility evidence. Accelerator CPU fallback continues to use its checked
single-item body inside the existing batch. See the [fallback plan](../plans/2026-12-26-153929-accelerator-cpu-fallback-ssa.md).

## Preparing contract proofs · 30 December 2026

[Constant substitution](../plans/2026-12-30-215451-proof-preparation.md)
uses the same expression traversal for positional arguments and visible
top-level constants. Each pass substitutes once per original occurrence.
An argument that contains another parameter name retains its caller meaning.
Constant expansion may revisit replacements on subsequent rounds, up to
eight. Parameter names and local shadows hide top-level constants even
inside a chain. A self-reference leaves the identifier unchanged.

The checker folds a private copy of the goal and each current fact before
adding inline call postconditions. A new request reads the current bindings
and path facts again. No proof verdict is cached. The existing call-site
contract gate and guard consumers retain their original obligations.

## Global bindings in the checker · 30 December 2026

[State initialization](../plans/2026-12-30-223030-checker-seeds.md)
classifies state, hardware inputs and runtime invariants once per checked
revision. Each body starts with private copies of the global bindings,
mutable locations and read-only names. A member can read an input pin or
an initialized global under the same rules as a top-level body. The
initializer's temporary write permission, parameters and locals stay
within their own context. A new revision rebuilds the classification.

Top-level declarations request a context only in arms that check a body
or expression. An export recurses under the inner declaration's policy.
This leaves the checked-call recorder shared at revision scope and
preserves the separate elaboration path. No inference or proof result
is memoized.

The ordinary checker and elaborator initialize borrowed declaration
tables directly. A standalone context still starts with empty tables.
When both contract expressions are literal Booleans, neither can refer
to parameters or the result. The checker and elaborator omit that
temporary scope. They leave the expressions intact for declaration
validation, path assumptions and proof. Either nonliteral condition
retains the full scope, including implicit size parameters.

## Call-site fact search · 31 December 2026

[Proof search measurements](../plans/2026-12-31-001102-proof-search-cost.md)
separate the local call-site prover from the SMT entry used by other
checks. Each precondition query finishes simplification and appends
derived length facts before creating its fact index. The index borrows
that fixed sequence for one query. Structural matches and definition
expansion still read the expressions. The first linear search creates
slots in source order. A slot records a normalized comparison or a
failed conversion only when reached. Subsequent conjuncts, retries,
difference constraints, linear elimination, refutation and interval
reasoning reuse those results. Neither verdicts nor facts survive the
query. Relevance selection and elimination limits remain local to each
goal.

A disjunction succeeds with a proven alternative or complementary
alternatives within the goal. A fact contradicting one alternative
does not establish the others. When every alternative is refuted the
disjunction is refuted. Otherwise an unresolved alternative keeps
the result unproven unless another alternative succeeds.
