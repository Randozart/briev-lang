# Value-Destination Ownership — Architecture & Decision Record

**2026-10-30.** Status: **accepted implementation design; implementation in
progress.** This record fixes the generalized destination/ownership model for
compiler-generated value lowering. It is not a language-surface change: Briev
source syntax, contracts, visibility, and public/runtime ABIs remain unchanged.

**Execution plan:**
`docs/plans/2026-10-30-generalized-value-destination-ownership.md`

**Reconciliation and evidence:**
`docs/plans/2026-10-29-destination-ownership-reconciliation.md`

**Companions:** `derivation-not-recognition.md`,
`proof-vs-shape.md`, `layout-contracts.md`,
`llvm-memory-management.md`, `boundary-ownership` analysis,
`backend-architecture.md`, and the Phase 9 ownership-algebra lineage.

---

## 0. Decision in one sentence

**The compiler derives a destination/ownership plan from semantic values and
proofs; backend lowering consumes that plan through shared helpers; unsafe
destination reuse, hidden register-name heuristics, and unsupported LLVM
assumptions are forbidden.**

No Briev syntax is added. Unknown ownership boxes/copies. Proven ownership may
select faster internal representations.

---

## Part I — Context

### 1. Problem

The LLVM backend contains several partial lifetime systems:

- enum `%enum_out`, `%esrt`, `%einl`, and `sret` paths;
- `retain_enum_return`;
- `own_enum_value`;
- tail-loop carriers;
- object malloc and field-store specialization;
- state/list/object destination handling;
- loop-engine liveness and foreach alloca demotion;
- boundary ownership computed but not consumed by LLVM;
- allocation analysis not uniformly consumed by composite lowering.

These encode pieces of the same question:

> Where does a semantic value live, who owns it, when may it alias, and when
> must it be copied?

Because the answer was previously derived in scattered backend paths, fixes
became local and fragile. Failed experiments showed the cost:

- removing enum copies produced dangling callee-frame pointers;
- narrowing copies to identifiers restored `server_loop_gate` failures;
- ad-hoc destination metadata repeatedly produced aliasing/lifetime crashes;
- ScalarValue aggregates alone did not remove the dominant `WsFrame` cost;
- a hand destination-reuse prototype reached old-baseline performance but was
  incorrect without complete ownership semantics.

The problem is therefore not enum-specific. It is a **generalized value
destination and ownership problem**.

### 2. Existing foundation

Phase R1 landed `AnalysisResults.destination_ownership`:

- stable semantic value IDs;
- origins, uses, sinks, escapes, and copy points;
- callable summaries;
- call-site obligations;
- conservative destination classes;
- deterministic diagnostics.

Phase D1 completed the generalized schema on 2026-10-30: value shapes,
callable/parameter/result/hidden-ABI plans, call argument/result plans, loop
plans with `LoopCarrier` facts, boundary plans, proof/fallback reasons, and
`export` wrapper indexing. The production plan is constructed after all R1
facts are aggregated. It is still analysis-only; the backend does not consume
it yet.

Other analyses already contain necessary inputs:

- `EnumLayoutPlanner`;
- `EnumRepresentationPlan`;
- `TailLoopPlan`;
- `TailCarrierPlan`;
- `global_lifetime`;
- `boundary_ownership`;
- `defn_liveness`;
- transition/reactor graphs;
- allocation analysis;
- spawn/SoA plans;
- loop-engine liveness.

This record defines the contract that reconciles them.

---

## Part II — Model

### 3. Semantic values and physical destinations

A Briev semantic value is independent of its physical destination. A
destination is the compiler-selected storage that receives a materialized
value.

Destinations include:

- SSA scalar/aggregate;
- caller-owned result slot;
- local alloca/scalar-replaced object;
- stable loop/recursive carrier;
- state cell;
- collection element;
- object field;
- heap box;
- ABI boundary buffer.

A destination may be read or overwritten only inside its owner lifetime. No
destination pointer may escape to a consumer that outlives that owner unless
the value is copied into a destination owned by the consumer.

### 4. Value shape

`ValueShape` is derived from concrete type/layout facts:

- scalar;
- enum;
- object;
- tuple;
- collection;
- slice/view;
- closure;
- task;
- reference;
- opaque/external.

Shape records payload words, inline words, boxed fallback, recursion, and
external ABI status. It is target-independent; target width and ABI conversion
are applied by lowering.

Shape is derived from concrete layout facts, never from Briev type names in
backend match arms.

### 5. Ownership classes

| Class | Meaning |
|---|---|
| `Owned` | this value/destination owns its storage |
| `Borrowed` | source lifetime dominates all uses |
| `Consumed` | last use consumes the value |
| `Shared` | proof permits shared observation without mutation |
| `Unknown` | safe fallback; box/copy |

Missing proof is `Unknown`. `Unknown` never selects destination forwarding,
zero-copy, or scalar replacement.

### 6. Destination classes

| Destination class | Meaning | Requires proof |
|---|---|---|
| `ScalarValue` | scalar/small aggregate in SSA | no escape; no object-payload escape |
| `CallerDestination` | helper writes caller-owned result slot | complete write, lifetime, non-overlap |
| `ScalarReplacedObject` | object becomes local fields | no field address escape |
| `StableCarrier` | loop/recursive lifetime destination | carrier outlives live range; non-overlap |
| `PackedMemory` | concrete inline layout | container owns complete value |
| `ZeroCopyView` | borrow/view | lifetime dominates use; no mutation overlap |
| `Boxed` | canonical heap-owned fallback | always legal |
| `Unknown` | proof unavailable | always box/copy |

### 7. Obligations

Parameter obligations:

- `Value`;
- `Borrow`;
- `Consume`;
- `Owned`;
- `Shared`;
- `CopyFromBorrow`;
- `Unknown`.

Result destinations:

- `Void`;
- `SsaValue`;
- `CallerDestination`;
- `Boxed`;
- `Unknown`.

Unknown parameter/result obligations are conservative. They may be refined by
callable summaries, but never by emit-time guesses.

---

## Part III — Decisions

### D1. One frontend plan owns destination decisions — DECIDED

All destination, ownership, alias, escape, copy, carrier, and ABI-boundary
decisions come from `AnalysisResults.destination_ownership`.

Backend lowering consumes the plan. It must not infer ownership from:

- LLVM register names;
- local destination maps;
- instruction context;
- function name patterns;
- Briev type-name match arms;
- algorithm structure.

### D2. Stable semantic value IDs — DECIDED

A semantic value ID is independent of LLVM register numbering.

It must include:

- callable identity;
- value kind;
- canonical source path;
- lexical/iteration scope identity;
- incarnation where a binding is reassigned.

Value IDs must be deterministic and stable across LLVM register renaming. They
are not required to survive arbitrary AST rewrites, but each rewrite must map
old facts to new IDs or invalidate the affected facts conservatively.

### D3. Proof-selected representation — DECIDED

Faster representations are selected only with proof.

| Representation | Required proof |
|---|---|
| `ScalarValue` | no escape; no object-payload escape |
| `CallerDestination` | complete write; lifetime covers all uses; no input overlap |
| `ScalarReplacedObject` | no field-address escape; all uses visible |
| `StableCarrier` | carrier outlives live range; non-overlap with temporary |
| `PackedMemory` | container owns complete value |
| `ZeroCopyView` | lifetime dominates use; no mutation overlap |
| `Boxed` | always legal |
| `Unknown` | always box/copy |

No source syntax is required or permitted to request these.

### D4. Unknown proof boxes/copies — DECIDED

Unknown or partial ownership is represented as `Boxed` or explicit copy.

Missing proof costs performance only. It cannot affect correctness. The
fallback reason must be retained by diagnostics/reports.

### D5. No internal stack pointer escape — DECIDED

A destination pointer may not be consumed after its owner lifetime ends.

If a value escapes, lowering must either:

1. write it into a destination owned by the consumer;
2. copy it into a stable carrier;
3. materialize a boxed value; or
4. use a proven borrowed/zero-copy form whose lifetime dominates every use.

### D6. Every representation crossing is explicit — DECIDED

Conversions must go through shared lowering helpers:

- construct into destination;
- copy;
- materialize box;
- unbox;
- load/store field;
- load/store collection element;
- project enum tag/payload;
- create caller destination;
- create stable carrier;
- convert internal ↔ ABI.

No emitter may scatter ownership-specific `ptrtoint`, `inttoptr`, `memcpy`, or
destination selection decisions.

### D7. Atomic callable ABI plans — DECIDED

A callable's result/parameter/hidden-ABI plan is selected once and consumed by:

1. the function signature;
2. parameter binding;
3. body return paths;
4. every call site.

No callable may mix legacy and destination-plan prototypes. No call site may
assume a prototype absent from the callee plan.

### D8. Public and runtime ABI remain frozen — DECIDED

The migration does not change:

- exported function ABI;
- C/JS runtime helper ABI;
- collection runtime block layout;
- String/Blob layout;
- closure environment ABI;
- task scheduler ABI;
- wasm JS shim protocol;
- executable observable behavior.

If a future lane changes a frozen layout, it is a separate versioned ABI lane,
not part of destination-ownership migration.

### D9. Internal helper ABI may change — DECIDED

Hidden internal parameters and result destinations may change if the callable
plan proves them and every call site is emitted atomically.

Examples:

- object-result destination;
- enum-result destination;
- loop carrier;
- scalar-replaced object return form.

These are compiler-internal, not author-visible.

### D10. Explicit copies are allowed — DECIDED

A copy is not a failure. It is the correct lowering when:

- source and destination overlap;
- live ranges overlap;
- ownership is unknown;
- value escapes its current owner;
- ABI requires a materialized form.

Only proof-backed copies may be removed.

### D11. LLVM is not replaced or fought — DECIDED

The compiler emits explicit semantics and truthful attributes. LLVM remains
responsible for:

- SSA construction;
- SROA;
- inlining;
- alias analysis;
- instruction scheduling;
- register allocation;
- target lowering.

The destination model avoids:

- phantom handles;
- hidden pointers into dead frames;
- unsupported `noalias` / `nocapture`;
- destination reuse with unknown overlap;
- metadata that blocks SROA/inlining without proof.

### D12. No new Briev syntax — DECIDED

This migration adds no source syntax.

No ownership keyword, strategy keyword, move annotation, destination
annotation, or author-facing proof marker is introduced.

If existing Phase 9 ownership declarations already carry a proof, lowering may
consume them. This design does not require new syntax.

### D13. Conservative diagnostics are mandatory — DECIDED

Every non-boxed destination records its proof. Every boxed/copy fallback
records its reason.

Diagnostics must expose:

- representation class;
- destination class;
- owner;
- escape set;
- copy obligation;
- proof kind;
- fallback reason;
- call-site destination;
- ABI conversion.

Diagnostics are compiler data, not user-facing warnings.

### D14. Backend type-name matching remains forbidden — DECIDED

Destination facts are keyed by concrete shape, ownership, effect, and proof.
Backend lowering must not redispatch on `Result`, `WsFrame`, `List`,
closure, or any source type name.

Generic shape classes may drive lowering; specific type names may not.

### D15. Boundary ownership must be consumed — DECIDED

`boundary_ownership` currently exists but LLVM lowering does not consume it.
Destination lowering must consume the boundary lattice at:

- exports;
- foreign calls;
- runtime helper boundaries;
- wasm/web view boundaries;
- task scheduler edges;
- persisted-state edges.

Public/runtime external forms remain frozen. Internal-to-boundary conversion
is explicit.

---

## Part IV — Lowering architecture

### 16. Shared lowering module — DECIDED

Add:

```text
src/backend/llvm/value_lowering.rs
```

It exposes one contract for all representation crossings.

Required operations include:

- `store_value_to_destination`;
- `copy_value`;
- `move_value`;
- `materialize_box`;
- `unbox_value`;
- `construct_enum_in_destination`;
- `construct_object_in_destination`;
- `construct_tuple_in_destination`;
- `project_enum_tag_payload`;
- `project_object_field`;
- `project_tuple_element`;
- `load_collection_element`;
- `store_collection_element`;
- `create_caller_destination`;
- `create_stable_carrier`;
- `copy_to_stable_carrier`;
- `convert_internal_to_abi`;
- `convert_abi_to_internal`.

No destination/ownership conversion may be emitted outside this module.

### 17. Atomic callable emission — REQUIRED

For each callable:

1. read its destination plan;
2. select hidden ABI parameters;
3. emit signature;
4. bind parameters from the same plan;
5. emit body using value/call plans;
6. emit return paths using the same result plan;
7. emit all call sites using the same plan.

A callable must not mix plan-derived and legacy ABI decisions. A call site must
not mix prototypes with its callee.

### 18. Compatibility mode is migration scaffolding — DECIDED

During migration, per-callable lowering modes may exist only if:

1. the callable is non-exported;
2. the full direct/call graph is same-mode;
3. no public/runtime boundary directly observes mixed forms;
4. the mode is recorded and removable.

Compatibility mode is not the endpoint. Lane F removes it.

---

## Part V — Proof rules

### 19. Destination forwarding proof — REQUIRED

Destination forwarding is legal only when:

1. the callee writes the complete destination on every returned path;
2. destination lifetime covers every use;
3. destination does not overlap any input live across the call;
4. no other live value reads old destination contents during construction;
5. no hidden escape occurs;
6. recursion/loop interaction uses a proven carrier;
7. target widths agree;
8. ABI is internal or covered by a wrapper.

If any condition fails, allocate a fresh destination and emit an explicit copy.

### 20. Scalar replacement proof — REQUIRED

Object scalar replacement is legal only when:

1. the object is small by concrete layout;
2. no field address escapes;
3. no state/list/closure/task/FFI use escapes;
4. every field use is visible in the value graph;
5. materialization at escape is expressible.

Otherwise the object remains boxed.

### 21. Carrier proof — REQUIRED

A stable carrier is legal only when:

1. carrier lifetime spans every live iteration;
2. temporary and carrier do not overlap;
3. backedge copies preserve all live values;
4. recursive reentry does not overwrite a live outer carrier;
5. loop exit consumes the final carrier or copies it.

Unknown loop lifetime uses boxed/copy or existing conservative carriers.

### 22. Zero-copy proof — REQUIRED

A zero-copy/borrowed form is legal only when:

1. source lifetime dominates every use;
2. no mutation overlaps a read;
3. ABI accepts borrowed/zero-copy form;
4. owner is recorded.

Otherwise materialize/copy.

### 23. Proof meet is conservative — REQUIRED

| Fact A | Fact B | Meet |
|---|---|---|
| same proven class, non-overlap | same proven class, non-overlap | keep class |
| different proven classes | any | boxed/copy |
| proven | unknown | boxed/copy |
| non-overlap | maybe-overlap | maybe-overlap |
| function-local | escapes | escaped |
| internal | external | boxed/boundary |
| loop-local | loop-carried | loop-carried |

No proof may be invented. Missing proof is safe fallback.

---

## Part VI — Migration

### 24. Generalized interface first, lane migration second — DECIDED

The fact schema, lowering helpers, ABI contract, and gates cover all value
classes before backend migration.

Migration proceeds in independently gated lanes:

| Lane | Domain |
|---|---|
| A | scalar enum/`Result` |
| B | small non-escaping objects |
| C | state/collections/tuples/slices |
| D | loops/recursion/carriers |
| E | closures/tasks/ABI boundaries |
| F | cleanup/retirement |

Each lane must preserve observable behavior and external ABI.

### 25. Lane A — scalar enum/`Result` — REQUIRED

Scope:

- two-word scalar enums;
- enums boxed by concrete layout;
- constructor/match agreement;
- scalar SSA versus caller destination;
- internal sret replacement.

Non-scope:

- object payload scalar replacement;
- collection/state layout changes;
- public ABI changes.

Gate:

- `server_protocol_gate`;
- `server_loop_gate`;
- JSON round-trip;
- ws codec parity;
- all recommender server gates;
- `cargo test --lib`;
- full IR determinism.

### 26. Lane B — small object scalar replacement — REQUIRED

Scope:

- small object construction;
- field-level local representation;
- field escape/materialization;
- object argument/return destinations;
- `WsFrame`-shaped values as the first performance case.

Gate:

- exact `ws_frame` output;
- no malloc for proven eligible objects;
- corrected performance target;
- ASan/stack-use-after-return checks where available;
- full recommender/server/browser gates.

### 27. Lane C — containers/state — REQUIRED

Scope:

- state load/store;
- collection construction/insert/index;
- tuple construction/access;
- object field load/store;
- slices/views;
- boxed fallback.

Frozen runtime layouts do not change. Destination facts govern internal
representation and conversion at container edges.

Gate:

- recommender PostgreSQL/server suites;
- wasm32 state/list/object fixtures;
- collection parity;
- JSON/list/object round trips.

### 28. Lane D — loops/recursion/carriers — REQUIRED

Scope:

- foreach;
- countable loops;
- version-DAG loop fields;
- direct tail recursion;
- recursive carrier reuse;
- reactor tick lifetime.

Gate:

- FSM `BOUND 0..8`, `1M`, `50M`;
- recursive carrier fixtures;
- no stack growth;
- no per-iteration malloc for proven carriers;
- loop-engine tests.

### 29. Lane E — boundaries — REQUIRED

Scope:

- exports;
- foreign calls;
- runtime helpers;
- wasm/web views;
- task scheduler edges.

Public/runtime forms remain frozen. Internal-to-boundary conversion is explicit
and consumes boundary ownership.

Gate:

- C/JS export round trips;
- task/async suites;
- browser fake-peer and I11;
- wasm32 ABI tests;
- `--no-stdlib` parity corpora.

### 30. Lane F — retirement — REQUIRED

After all value classes are proven:

1. remove `%enum_out`, `%esrt`, `%einl`;
2. remove `retain_enum_return`;
3. remove `own_enum_value`;
4. remove old enum/object destination metadata;
5. remove backend lifetime heuristics;
6. remove compatibility mode;
7. update architecture docs and AGENTS reference;
8. run final release evidence.

---

## Part VII — Testing and evidence

### 31. Differential correctness — REQUIRED

Every migrated callable/value class must pass:

- native output comparison;
- wasm output comparison where applicable;
- state-visible result comparison;
- exit-code comparison;
- browser DOM/text comparison where relevant;
- small-bound and large-bound runs;
- JSON/list/object round trips.

### 32. IR evidence — REQUIRED

For behavior-preserving refactors:

- capture function-level IR before/after;
- expected differences are limited to destination form/copies;
- unrelated register/code-shape changes must be explained;
- byte-identical output remains required for non-lane refactors.

### 33. Sanitizer evidence — REQUIRED

Native lifetime-sensitive lanes run sanitizer checks where practical:

- ASan;
- stack-use-after-return;
- bounded and large workloads.

Every report is investigated. Reports are not ignored.

### 34. Proof audits — REQUIRED

For every non-boxed plan fact:

1. verify proof status;
2. verify destination lifetime;
3. verify overlap proof;
4. verify hidden ABI consistency;
5. verify boundary conversion;
6. verify no fallback contradiction.

### 35. Performance evidence — REQUIRED

Benchmarks use actual release link commands and interleaved A/B timing.

Minimum lanes:

- `ws_frame`;
- FSM;
- SPSC;
- arena_bump;
- recommender;
- full runtime suite.

Targets:

- exact output;
- no hot-path malloc for proven non-escaping values;
- `ws_frame` ≤ corrected safe target;
- no unexplained regression;
- every improvement linked to proof class.

---

## Part VIII — Consequences

### 36. Positive consequences

- One ownership model replaces scattered lifetime systems.
- Backend lowering becomes auditable.
- Destination forwarding becomes proof-driven.
- Object scalar replacement has a general mechanism.
- Loop carriers, enum returns, and object destinations share one contract.
- LLVM receives honest, optimizer-friendly IR.
- Unknown ownership is safely conservative.
- Future backends can consume the same target-independent facts.

### 37. Negative consequences and accepted costs

- More upfront analysis infrastructure.
- Temporary dual lowering paths during migration.
- More conservative fallbacks initially.
- Additional diagnostics and evidence obligations.
- Object scalar replacement requires a dedicated lane.
- ABI switches require atomic callable updates.
- Boundary conversion requires wrappers.

These costs are accepted because they replace repeated miscompile-prone ad-hoc
lifetime patches.

### 38. Non-goals

- No garbage collector.
- No source-level ownership syntax.
- No user strategy keywords.
- No app-specific lowering.
- No algorithm recognition.
- No public ABI break.
- No runtime C/JS layout break.
- No broad tail-loop enablement without carrier proof.
- No contract weakening.
- No GPU-specific destination lowering in this lane.

---

## Part IX — Invariants

### I1 — Lifetime invariant

No destination is read after its owner lifetime ends.

### I2 — Ownership invariant

Every value use has an owner-compatible ownership class.

### I3 — Overlap invariant

Destination forwarding requires proven non-overlap. Otherwise explicit copy.

### I4 — Representation invariant

Every representation crossing uses shared lowering helpers.

### I5 — ABI invariant

Public/runtime ABI remains frozen. Internal ABI plans are atomic per callable.

### I6 — Fallback invariant

Unknown or ambiguous ownership uses boxed/copy.

### I7 — Proof invariant

Faster internal representation requires proof. Proof absence is safe.

### I8 — Backend invariant

Backend lifetime decisions come from `AnalysisResults.destination_ownership`,
never from register names, type names, algorithm shape, or local emit context.

### I9 — Diagnostic invariant

Every destination choice and fallback has a machine-readable reason.

### I10 — Migration invariant

During migration, no callable emits mixed plan/legacy prototypes.

---

## Part X — Alternatives considered

### A. Keep enum-only destination work

Rejected. `ws_frame` proved the dominant cost is object payload lifetime, not
the two-word enum alone. Enum-only machinery would require later generalization
and another rewrite.

### B. Continue ad-hoc backend metadata

Rejected. Repeated failures showed backend-local metadata cannot safely
represent ownership, aliasing, escape, and destination lifetime.

### C. Emit two-word aggregates for all enums

Rejected as the complete solution. It did not remove object allocation and did
not recover target performance. It may remain a representation choice for
scalar values under proof.

### D. Unsafe no-copy optimization

Rejected. It returned pointers into dead frames and matched output only by
coincidence/undefined lifetime.

### E. Heap-box everything

Retained as fallback, not default. It is safe but loses proven destination and
scalar-replacement performance.

### F. Introduce user ownership syntax

Rejected for this lane. Existing facts/proofs are sufficient for internal
lowering. Any author-facing syntax would require a separate derivation-gap
proposal under the keyword admission process.

### G. Let LLVM solve everything without destination facts

Rejected. LLVM cannot recover missing ownership/lifetime semantics from IR
that hides those facts behind integer handles.

---

## Part XI — Open items

1. Choose durable `SemanticValueId` serialization form.
2. Define exact call-graph handling for same-name definitions.
3. Define object scalar-replacement size threshold from layout/benchmark data.
4. Decide when loop-carried facts consume reactor transition graphs directly.
5. Integrate Phase 9 ownership declarations with destination proof meet.
6. Define boundary ownership meet for runtime helpers.
7. Add wasm/native destination lowering conformance corpus.
8. Add destination-plan snapshots to determinism tooling.
9. Add fallback-reason reports to benchmark evidence.
10. Define migration schedule for non-LLVM backends.

Open items do not block Lane A. Items affecting correctness must be resolved
before their lane starts.

---

## Part XII — Status

**Decision:** accepted.

**Implementation:** in progress on
`feat/generalized-value-destination-ownership`.

**Current phase:** D8 retirement has started after P0, P3 alias coverage, and
D7a–D7h completed. The legacy `TailCarrierPlan` and `variant_payload` metadata
are gone; recursive carriers are emitted directly and runtime enum layout/binding
reads only `EnumLoweringPlan`. The planner is no longer backend state; it is a
local join input, constructor tags/discriminants are plan-owned in declaration
order, and enum-name checks read the generalized plan's declared-enum map. D4b inline enum-object payloads stay disabled
after the `-O1` `net_stack_helpers` miscompile. D8 retention audit found both
`own_enum_value` and `retain_enum_return` still carry unique obligations; no-op
probes failed daily gates and real recommender I11 respectively. P2 now analyzes object-member bodies under type-qualified owners and switches
the destination owner during inlined member emission. The generated-foreach
statement rewalk is deleted; member-body loop carriers come from the plan.

**Rollback:** delete `enum_lowering.rs` and its context field, restore emitter
reads of `enum_layout_planner`, and restore `defn_sret` from `sret_safe_defns`.
Delete `value_lowering.rs` and the enum fields from the generalized plan to
return to D1/D2 analysis-only state.

This record is authoritative for destination/ownership lowering. Implementation
status lives in the execution plan; do not edit historical evidence in place.

---

## Part XIII — Lifetime and reclamation (2026-11-03)

Full plan and phasing: `docs/plans/2026-11-03-lifetime-and-reclamation.md`.
This part fixes the durable decisions; it does not renumber Parts I–XII.

### D27. Lifetime is a proof in the destination plan — DECIDED

Every semantic value carries a derived `Lifetime`
(`Frame`/`TxnBody`/`StateField(i)`/`LoopCarrier`/`Program`/`External`) in
addition to shape/ownership/destination. It is derived from the existing
`SinkKind`/`EscapeKind` escape facts plus reactor reachability. There is no
second ownership analysis.

### D28. Allocation follows lifetime (construction-time strategy) — DECIDED

The region a value's lifetime names selects its allocation at construction,
reusing the `Alloc#` escape-DAG strategy bridge (`analysis/allocation.rs` →
`analysis_alloc_strategies`). Sinks must not copy values whose constructed
storage is already correct for the destination region. A heap aggregate may
not hold a frame-region element image: container and embedded enum images
share one lifetime.

### D29. Immutable images; copy-on-escape or destination threading — DECIDED

Shared images are immutable. When the source lifetime does not dominate the
destination, either construct into the destination (D19 conditions) or emit an
explicit copy (D22). Buffer reuse and free-on-overwrite are forbidden unless a
sole-escape/no-alias proof holds. This supersedes the rejected intermediary
"persistent buffer reuse" idea.

### D30. Reclamation follows lifetime; no GC, no pervasive refcount — DECIDED

`Frame`/`TxnBody` are reclaimed by the txn bump arena; `StateField` by an owned
slot (threading or proven free-on-overwrite) plus a scheduled final free;
`Program`/`Unknown` are boxed and leaked, reported by diagnostics; `External`
is boundary. No tracing GC. A runtime refcount is permitted only as a proven,
opt-in fallback for shapes that must be shared (D31), carrying the
firing/ownership proof the earlier free-check lacked.

### D31. Diagnostics make every fallback visible — DECIDED

`memcheck` and strict profiles report, per value/lifetime, the proven
deallocation point or the fallback with its reason. No silent leaks.

### D32. Async is a lifetime dimension — DECIDED

`async` worker threads mean cross-thread transfer is part of the proof. No
shared-slot reuse for concurrent writers; sendable/unknown values stay heap and
immutable. The explicit-concurrency contract is unchanged.

### D33. Consumption, linear tasks, and free/keep unify under this model — DECIDED

`~<-` consume, task linearity, and the `free`/`keep` hints express `Consumed`
ownership and reclamation points in the same plan; they are not a parallel
ownership system. `free` on a non-owned/untracked backing remains a no-op
today and becomes a verified deallocation point only for tracked owned images.

### D34. `async` is parallel by default where threads exist — DECIDED

`async` is a semantic declaration of simultaneous firing; the efficient default
is real parallel execution. Cooperative execution is a **declared capability
fallback** (with a diagnostic) for targets without threads, never a silent
downgrade. Substrate: `SysCall#(SYS_clone)` + futex (no pthreads, no C runtime),
restoring the parallelism Family H documented as lost.

### D35. Arenas are per-worker — DECIDED

The bump arena is per-worker. A shared worker-id global races under
`clone(CLONE_VM)`, so worker identity comes from **TLS** on thread-capable
targets (`clone(CLONE_SETTLS)`, FS-relative arena cursor); cooperative/embedded
targets use a single arena. `emit_arena_alloc` uses the current worker's
cursor; init/reset/free is per worker per tick. The shared `%State` arena
fields and the vestigial `%arena_mutex` are removed. (Corrected 2026-11-03:
worker-indexed global slots without TLS are unsound.)

### D36. `sync<group>` is a real join — DECIDED

In the parallel reactor, members of a fired sync group commit at a join
barrier; the cooperative group-commit path remains only in the capability
fallback.

### D37. Shared `%State` is safe for fields under the gate — DECIDED

The concurrency gate proves eligible `async` pairs have no XOR read-write
overlap and each tick reads pre-tick state; only the arena/allocator/output are
shared mutable infrastructure (per-worker/atomic). Cross-thread values are
immutable images with atomic handle swaps; no shared-slot reuse.

### D38. Async interleaving is contract-unspecified — DECIDED

Compiler/IR determinism is preserved; output interleaving across simultaneously
firing nodes is not. Tests compare per-txn sequences or run the cooperative
mode. This does not weaken the "never faster via a keyword" rule: parallel is
the default for the semantics, not an opt-in speed keyword.

**Migration:** Phases 0–7 in the plan. Unknown ⇒ box/copy/leak at every phase.
**Rollback:** delete this part; D1–D26 remain authoritative.

---

### D39. A nameless owned value gets an inserted destination — DECIDED

**2026-11-21 (K3).** A value that is owned (allocated by the expression that
produced it) and consumed by nobody — no binding, no parameter that consumes
it — has no destination for the scope sweep to release. Two shapes reach
codegen today and both leaked every call:

1. a selector's losing candidate blocks (an inline `[1]`/`[42]` argument in a
   multi-candidate runtime pick);
2. an owned temporary in a **borrowed** argument position
   (`append_str(b, substr(s, a, b))` — the copy is neither kept nor freed by
the callee, and the caller has no name for it).

Both are repaired the same way: the frontend pass that decides ownership
(`src/hir/owned_storage.rs`) gives the value a destination — a pure-insert
`HirStmtKind::LetInsert` binding before the statement, a `ReleaseOwned` after
it, or at scope end when the value must survive the statement. Loop bodies get
the pair per iteration, because that is the lifetime.

Constraints that follow from this record:

- **Pure inserts carry no AST slot.** The body walk pairs HIR statements with
  AST statements one-for-one; a net-new counted statement breaks the pairing
  and silently drops every inserted release. `LetInsert` and `ReleaseOwned`
  are therefore emitted natively and never counted.
- **The release type follows the value, not its stamp.** A list literal has no
  collection type of its own in the HIR, so it is derived from the elements;
  the literal's stamp can be the element type or the declared parameter type,
  which would pick a `free()` release for a collection handle.
- **A replaced argument keeps its original carrier stamp**, and the inserted
  binding records the REGISTER's type: restamping makes the argument adapter
  convert a value the callee already takes directly (`inttoptr ptr` — invalid
  IR).
- **Refusals are conservative.** No escape-visible position, no intrinsic
  argument (an intrinsic takes raw words whose retention no escape summary
  models — freeing after a `Store#` would dangle whatever now holds the
  value), and no value whose type cannot be named. Those keep leaking exactly
  as before: a leak is a budget problem, a wrong release is a correctness bug.

**Evidence:** ASan two-point slope on the kiosk daemon, 101.4 → 56.6 (D37-era
selector losers) → 42.0 KB/call; allocations 1,148 → 904 per call; emitted
`malloc` sites unchanged while `coll_destroy`/`free` sites grow.
**Rollback:** delete the hoist pre-pass; the selector branch and the accounting
invariants are independent of it.

---

### D40. An insert publishes the value's owned locals — DECIDED

**2026-11-28.** An insert (`dest <- value`) stores the value into a container.
The container's element store aliases the value's storage — including a
struct's nested handles — so every owned local mentioned in `value` escapes
the frame with the container. The release pass must therefore treat the
insert's value as an escape position, exactly like a store into a non-local
field, and drop ownership of those locals rather than release them at scope
end.

Before this decision `src/hir/owned_storage.rs`'s `rewrite_list` had no
`ArrowAssign` arm: the statement fell into the catch-all, `uses()` never ran on
the value, and an owned local named inside it was destroyed at the defn's exit
while the returned container still referenced it. A `defn` that created a
`List<struct>` with a nested `List` field, appended to it, and returned it
handed the caller a dangling element handle (SIGSEGV). `List<List<Int>>`
(inserting a nested list directly) failed the same way. `List<String>` and
scalar inserts were safe by accident: no owned `List` local was named.

**Rule:** an insert is a store. The target is a read (borrow); the value is an
escape. `uses()` already visits struct-literal fields and list elements with
`use_arg(.., Mode::Escape, ..)`; the `ArrowAssign` arm simply gives it the
chance to run. The transfer is not a leak for the returned-container shape —
the container owns the storage and the caller frees it when the container
dies.

**Evidence:** the two `List<struct>`/`List<List<Int>>` shapes SIGSEGV before
and print correctly after; the only IR delta is the removal of a release that
dangled the returned storage. Tests:
`inserting_an_owned_list_into_a_returned_container_transfers_it`,
`inserting_an_owned_list_into_a_returned_nested_list_transfers_it`,
`inserting_a_scalar_leaves_unrelated_owned_locals_released`, and the native
gate `tests/list_struct_return.rs`.
**Rollback:** delete the `ArrowAssign` arms in `rewrite_list` and `use_stmt`;
no other accounting depends on them.

