# LLVM Backend Memory Management

**Date:** 2026-06-23
**Last updated:** 2026-12-27
**Status:** Current, with active destination-ownership migration

## Wasm32 loop storage (2027-01-01)

A loop-local declaration needs a fresh value each iteration. A private
scalar can reuse one stack slot per declaration per call. The
[placement pass](../../src/backend/llvm/private_slots.rs) checks emitted
functions after both emission paths finish. A fixed scalar temporary
followed immediately by its initializing store qualifies when every
other occurrence is a direct, ordinary load or store through that slot.
An address passed to another operation, a volatile or atomic access,
dynamic storage or an unknown use prevents reuse. The check is
conservative and specific to the backend’s emitted IR.

Only the allocation moves to entry. Initializers and guarded updates run
where written. Each shadow retains its own register. This lets the existing
LLVM promotion pass eliminate private slots before Wasm instruction
selection. The [runtime test](../../tests/loop_storage.rs) exercises
nested counters, conditional updates and repeated calls.

## Scalar conversions

The [LLVM conversion helper](../../src/backend/llvm/helpers.rs) reads the register evidence and semantic type in the active backend. Callers pass the expected LLVM type and the source value. Passing a cloned type universe used to duplicate the registry for each converted element even though the helper ignored that argument. Handle width adaptation and native storage widths retain their existing rules.

## Value destination ownership (2026-10-30)

The compiler is migrating to a generalized destination/ownership model. The
authoritative decision record is
`value-destination-ownership-decision-record.md`; the execution plan is
`docs/plans/2026-10-30-generalized-value-destination-ownership.md`.

Rules added by that record:

- every semantic value has a destination/ownership fact;
- backend lowering consumes `AnalysisResults.destination_ownership`;
- unknown ownership boxes/copies;
- proven non-escaping objects may become SSA/local fields;
- proven caller destinations may replace hidden result copies;
- proven loop/recursive values use stable carriers;
- every representation crossing uses shared lowering helpers;
- public/runtime ABI remains frozen; internal helper ABI switches atomically
  per callable;
- no destination pointer may escape its owner lifetime.

Do not add new ad-hoc destination metadata to `FunctionContext`. Destination
decisions belong in the plan and shared lowering helpers.

D3 (2026-10-30) joins frontend enum facts with the target-configured
`EnumLayoutPlanner` in `EnumLoweringPlan`. Enum construction, match/projection,
value retention, image width, and value representation read the joined entry;
missing entries fall back to the planner. The backend validates constructor/
match tag agreement in debug builds. Physical layout remains owned by
`EnumLayoutPlanner`; the semantic plan never guesses word counts.

D4 (2026-10-30) also allows a small plain object/struct payload (<= 8 words) to
live inline in an internal enum image. This path is currently **disabled**
(`OBJECT_PAYLOAD_INLINE_ENABLED = false`): `net_stack_helpers` miscompiled at
`-O1` through the i64 handle round-trip. Keep object payloads boxed until the
lifetime/alias proof covers that round-trip. Construction writes the object
fields directly into the payload or copies its byte image; match binds a pointer
to that payload. Exported enums, collections, protocol types, and layouts whose
field width cannot be bounded stay boxed. An emission assertion checks the
actual object size against the reserved payload width. `ws_frame`'s second
`WsFrame` allocation is removed by this path.

D4 slice 4 adds `object_repr.rs`. An object-returning defn gets a hidden
caller-owned image only when every return is a direct object literal and every
call result is consumed by a non-retaining parameter. The callee writes fields
into `%object_out`; unsupported call positions keep the boxed ABI. `ws_partial`
uses this path, removing the last per-frame `WsFrame` allocation.

D5a (2026-10-30) adds destination records for state stores, collection
inserts, object-field stores, and tuple constructions. D5b lowers an object
literal to a function-frame image only when every observed value of that
owner/type is non-escaping. Loop construction and `&object` are explicit
escapes. Frozen runtime layouts do not change.

D6a (2026-10-30) moves recursive tail carriers into
`GeneralizedDestinationOwnershipPlan.recursive_carriers`. The backend
reconstructs its carrier ABI view from that plan; per-tail-arm argument
classes distinguish an existing carrier from a temporary inline nested image.
Carrier lowering behavior is unchanged in this slice.

D6b routes stable-carrier seeding/backedge copies and inline enum image copies
through `emit_word_image_copy`; do not reintroduce scattered word-copy loops.

D6c/D6d/D6e unify loop-engine destinations in `LoopEnginePlan`.
`LoopShape.field_classes` carries the full write-set classification;
`LoopShape.local_fields` remains the canonical Local proof. The active engine
plan lives on `FunctionContext`; version-DAG, countdown, and PerFieldPhi paths
query it for `Phi`/`StateCarrier`/`LoopInvariant`/`Dead`. The propagated
local-field name set is retired, and a missing plan is a loud rejection.

D6f replaces the foreach assignment rewalk with `LoopPlan` carrier names and
records list elements as collection escapes. Heap containers can never retain
a function-frame object image.

D6g derives foreach carrier obligations: named scalar bindings are stable slots
with no separate image copy; named aggregates/boxed bindings require a backedge
copy. Unnamed loop temporaries remain iteration-local and never become carriers.

D5b lifetime correction (2026-10-31): a value stored into an object-literal
field records an object-field lifetime escape. The child aliases the parent's
lifetime, so it can never be a function-frame image unless the parent's own
lifetime proof covers both. This fixes the `HttpRequest` nested in `HttpParse`
miscompile (`net_stack_helpers`). Tuple elements record the equivalent
`TupleStore` / `TupleLifetime` escape; `tuple_object_alias` pins the runtime
behavior.

D6h lowers from those obligations. An attached plan is authoritative: absent
bindings stay SSA. Proven/conservative carriers get frame slots; unknown
ownership gets a conservative slot and warning.

D6i makes destination-plan attachment a required pipeline invariant. Lowering
rejects an unattached plan with an internal-compiler diagnostic; there is no
conservative all-bindings fallback.

D6j removes the reconstructed recursive-carrier ABI view. Carrier eligibility,
hidden slots, seeding, and image copies read proof-approved
`recursive_carrier_obligations` directly.

## Fixed-array values and storage

A fixed-array argument can cross an internal LLVM call as an aggregate value.
The callee can materialize it in the typed local parameter slot for indexed
access and load the aggregate again when forwarding it by value. Changes to
the local slot do not modify the caller's value. LLVM may eliminate the slot
when its address has no observable uses.

A fixed array therefore has two representations: a storage place is a `ptr`,
while a by-value result is `[N x T]`. Indexing, call arguments, return edges,
and struct-field stores reconcile them using the emitted representation fact,
not the syntactic expression shape. A pointer loads the aggregate image; an
aggregate value is materialized into its own local slot when a mutable place
is required. Loop-local materializations are deferred to the preheader so the
stack does not grow per iteration.

Plain-global assignments commit to their storage slot. They leave no cached
RHS for later reads across loops, branches, or calls. LLVM can forward the
stored value when its memory and dominance analysis proves it valid.

Hosted executable state above the backend's 1 MiB stack-placement ceiling
uses private zero-initialized module storage. This protects runtime-indexed
arrays when LLVM must retain the aggregate. Placement depends on emitted
state size and the target, and keeps the existing state pointer contract.
The reactor entry also omits its unused snapshot, keeping unoptimized
threaded builds from allocating a second state aggregate on the stack.

## Principle

The LLVM backend's memory strategy is: **%State lives on the stack; heap
allocation is the exception, not the rule.** By keeping the entire program
state in a single `alloca %State` at `main()` entry, LLVM's `mem2reg` +
SROA can promote every field to an SSA virtual register, eliminating
memory traffic entirely for the common case. Heap allocation (`malloc`)
is reserved exclusively for runtime-sized dynamic structures (collections,
strings, enum variants).

Contracts (`[pre][post]`) are not a correctness tax — they provide the
bound and liveness information that enables every optimization below.
Without contracts, the compiler would need runtime guards; with contracts,
it proves at compile time what can live on the stack, what can be
scalarized, and what can be precomputed.

## 0. Allocation Strategy Overview

The compiler selects an allocation strategy per `Alloc#()` call site through
a three-layer dispatch system:

```
Layer 1: Phase 4 DAG analysis (pre-codegen)
  Builds a dataflow graph of each txn/defn body, traces every allocation
  through assignments/returns/calls, detects escapes (returned, stored to
  state, passed to foreign calls). Assigns strategy per analysis_id.

Layer 2: Explicit override (2nd arg to Alloc#)
  Alloc#(size, Arena)       — PascalCase: intrinsic strategy
  Alloc#(size, "pool_serial") — quoted string: config template
  Alloc#(size, my_alloc_fn)  — identifier: user Briev function

Layer 3: Default heuristics (no analysis, no override)
  Arena scope active       → arena bump allocate
  Bounded scope + no escape → stack alloca (with runtime fallback)
  Default                  → @malloc
```

**Strategies:**

| Strategy | Storage | Free# behavior | Best for |
|----------|---------|----------------|----------|
| `Inline` | **not implemented** — no lowering exists | No-op | declared only; analysis never selects it (#208) |
| `Alloca` | Stack frame | No-op | Fixed-size, bounded scope |
| `Arena` | Arena (bump) | No-op | Many allocs with same lifetime |
| `RingBuffer` | Circular buffer | No-op (overwrite) | Streaming, producer-consumer |
| `Malloc` | Heap | `@free` | Dynamic lifetime, escape |
| `Config(name)` | Custom template | Config-dependent | Application-specific pools |

### 0.1 Allocation DAG Analysis (Phase 4)

**File:** `src/analysis/allocation.rs`

A pre-codegen pass builds a dataflow DAG for each txn/defn body:

```
Node types: Alloc, Assign, Return, StateWrite, Call
Edges: via possible value aliases (producer → consumer)

Forward trace: from each Alloc node through all consumer edges.
  If any reachable node is Return / StateWrite / Call → ESCAPED → Malloc
  If no escape path → default scope strategy (Arena / Alloca)
```

As of 2026-11-11, local bindings, assignments, returns, and escaping call
arguments share the same value-alias traversal. Reading a scalar with `Load#`
does not make that scalar alias the allocation containing it. Calls are also
walked independently for side effects; callee parameter-escape summaries
decide which argument positions need escape edges, with unknown callees
remaining conservative. This keeps `let n = Load#(p); term n` consistent with
`term Load#(p)` while `let q = p; term q` still escapes `p`.

Three pillars:
1. **Draw predictable paths** — DAG builder traces every dataflow edge
2. **Fold predictable paths** — non-escaping allocs become Alloca / Arena
3. **Verify DAGs** — provenance tracking (`is_local_provenance`) confirms escapes

2026-07-18 stated a fourth rule — "≤8B constant-size + no escape → Inline"
— and 2026-12-04 deleted it (issue #208). `Inline` promised that the
allocation would live in a parent struct field with accesses rewritten to that
field's offset; no such rewriting pass ever existed, so the emitter wrote the
constant `0` as the base pointer and the first `Store#`/`Load#` went to
address zero. A non-escaping allocation of any size now takes the same
Arena/Alloca path. The variant remains for `Config`/`Custom` strategy names,
and its emitter falls back to a real heap allocation with a warning.

### 0.2 Runtime Fallback

For dynamic-size allocs with Alloca strategy, emit a runtime size check:

```llvm
%cmp = icmp ule i64 %size, 4096
br i1 %cmp, label %stack, label %heap
stack:
  %s = alloca i8, i64 %size
  br label %done
heap:
  %h = call ptr @malloc(i64 %size)
  br label %done
done:
  %v = phi i64 [ %s, %stack ], [ %h, %heap ]
```

The threshold is configurable via `BuildOptions.stack_threshold` (default 4096).

### 0.3 Thread-Safe Arena

When `has_async_txns` is true (parallel dispatch), the arena allocator uses
CAS (`cmpxchg`) for concurrent bump allocation:

```llvm
; Sequential: load + add + store (racy in parallel)
%cur = load ptr, ptr %arptr
%new = getelementptr i8, ptr %cur, i64 %size
store ptr %new, ptr %arptr

; Parallel: cmpxchg loop (atomic, correct)
retry:
  %cur = load ptr, ptr %arptr
  %new = getelementptr i8, ptr %cur, i64 %size
  %cas = cmpxchg ptr %arptr, ptr %cur, ptr %new monotonic monotonic
  %ok = extractvalue { ptr, i1 } %cas, 1
  br i1 %ok, label %done, label %retry
done:
  ; %cur is the allocation address
```

On overflow (arena exhausted), acquires a mutex through `__mutex_lock__` /
`__mutex_unlock__`, re-checks under lock, grows via `realloc` if needed.
The growth path is taken only on the rare case of arena exhaustion.

### 0.4 Config-Driven Free# Dispatching

`emit_free` reads the allocation strategy from the `alloc_strategies` map:

| Strategy | emit_free behavior |
|----------|-------------------|
| `Inline` | No-op |
| `Alloca` | No-op |
| `Arena` | No-op |
| `RingBuffer` | No-op |
| `Malloc` | `call @free(ptr)` |
| `Config(name)` | Checks config: `free = "none"` → no-op, `free = "fn"` → `call @fn(ptr)` |

Config entries in `config/alloc-strategies.dbvl` can declare a `free` field:

```toml
[alloc.pool_serial]
template = "call ptr @pool_alloc(i64 {size})"
free = "none"  # pool reuse — no per-element free
```

### 0.5 Garbage Scheduling (Global-Lifetime)

2026-08-01 (Phase D2): this is a garbage **scheduler**, not a collector —
the compiler PROVES, at compile time, the reactor-ordered last transaction
that touches each heap-backed state field, and emits a `Free#` (routed through
`@__briev_free`) exactly after that transaction's body. Design:
`docs/plans/2026-08-01-global-lifetime-design.md`.

- **The pass** (`analysis/global_lifetime.rs`): for each field whose
  initializer is a `Malloc#`/`Alloc#`, computes the touch set
  (new `collect_statement_identifiers`) and the last ordered consumer in the
  transition graph's deterministic firing order. Conservative: a field with no
  provable last consumer is NOT freed (lives for the program).
- **Emission**: the countdown emits the scheduled frees in its exit block
  (`.cde_`, before `ret`), after the whole loop; the non-loop path emits them
  after the body. The handle is the field's STORED value loaded from `%State`
  (re-evaluating the initializer would re-malloc).
- **Soundness**: a field freed but touched later is structurally impossible
  (the scheduler only frees after the last ordered touch); **manually-freed
  fields are excluded** (a manual `Free#`, a `free x;`, or a `keep x;` + a
  scheduled free = double-free).
- **Calibration**: scheduled frees route through `__briev_free` (a runtime
  counter + `free`) so a test can assert frees == allocs via
  `__briev_free_count()`. `@__briev_free` is declared `argmemonly` (it only
  touches the pointer's memory) so a scheduled free doesn't clobber the module.
- **Observability as liveness**: the scheduled free makes the freed field's
  memory OBSERVABLE — dead table writes that a C compiler would eliminate stay
  alive in Briev. Benchmarks must be honest on BOTH sides (a read-modify-write
  whose RHS reads a previously-written slot keeps the C reference honest too).

### 0.6 The Free-Check — `free`/`keep` hints + consume destroys (Phase 5)

2026-08-01 (Phase 5): the garbage scheduler is extended with developer-facing
lifetime control and the consumptive-operators' runtime destroy. Design:
`docs/plans/2026-08-01-free-check.md`.

- **`free x;`** (`Statement::FreeHint`) — a VERIFIED contract: the backing of
  `x` is freed here. The typechecker marks `x` dead (a later read is a
  use-after-free error); the codegen emits the strategy-aware free
  (`emit_destroy_register`: only tracked Malloc/Custom backings are `@free`d;
  inline/arena/scalar backings are no-ops); the scheduler excludes `x` from its
  auto-free.
- **`keep x;`** (`Statement::KeepHint`) — SUPPRESS the scheduler's auto-free of
  `x` (it escapes). A `keep` on a field the scheduler would not free anyway is
  a redundant-keep warning (analysis → backend `warnings()`).
- **Consumptive destroys** (`Expr::Consume`) — `a ~= b`, `a ~+ b`,
  `dest ~<- src`, `~<- src;` record the consumed register in
  `pending_consumes`; `emit_statement_sequence` drains it at the statement
  boundary via `emit_destroy_register`. Scalars/unknown strategies are never
  freed (a scalar's value is not a pointer).
- **`brievc memcheck <file.bv>`** — the diagnostics subcommand: per heap-backed
  field, whether the scheduler proved a last use (and after which txn) or the
  field lives for the program, plus redundant keeps.
- **Refcount (not implemented)**: a per-fire decrement refcount is UNSOUND for
  multi-fire transactions (over-counts → premature free); the sound fallback is
  the developer-verified `free x;`.

## 1. Foundation: Stack-Allocated State

Every `main()` entry allocates `%State` via `alloca`:

```llvm
%state = alloca %State, align 8
```

Sources:
- `src/backend/llvm/loop_engine.rs:553` (folded main)
- `src/backend/llvm/loop_engine.rs:606` (folded memory main)
- `src/backend/llvm/loop_engine.rs:678` (SSA main)
- `src/backend/llvm/loop_engine.rs:1285` (pure counter)
- `src/backend/llvm/emit_toplevel.rs:1374` (init_state body)

### 1.1 `noalias nocapture` — Critical SROA Enabler

Every function that receives `%State*` annotates it as
`ptr noalias nocapture`:

- `emit_toplevel.rs:710` — generic state parameter emission
- `emit_toplevel.rs:1124` — precondition functions (`@pre_*`)
- `emit_toplevel.rs:1149` — async body functions
- `emit_toplevel.rs:1182,1223` — fused and composed functions
- `dispatch.rs:26,139` — `reactor_tick` (sequential and parallel)
- `loop_engine.rs:1306` — `step()` function (trg dirty-flag path)

The `noalias` attribute tells LLVM's alias analysis passes that no other
pointer aliases `%State`, enabling GVN to eliminate redundant loads.
The `nocapture` attribute tells LLVM the pointer never escapes — all
uses are within the function, enabling SROA to decompose `%State` into
scalars. Without these attributes, the entire stack-based strategy
collapses (`mod.rs:416-430`).

### 1.2 Path Selection Tree

> **2026-07-31 (frontend-driven dispatch):** the tree below is the legacy
> heuristic dispatch. Since Phase 1b the DECISION is computed once in the
> frontend (`AnalysisResults` / `LoopShape`) and the backend merely consumes
> it — see `docs/plans/2026-07-31-frontend-driven-dispatch.md` §5-§6 and
> `docs/architecture/backend-architecture.md` §5. The periodic-guard paths now
> go through the **countdown loop** (`loop_engine/counter.rs:
> emit_countable_countdown_main`) or the version-DAG; the per-field phi loop
> remains for non-periodic bounded loops.

The backend selects a codegen strategy at `mod.rs:2162-2190` by walking
a decision tree: all-const inputs within budget → precompute; else check
single foldable txn → pure counter or A005c per-field phi loop; else
A006 direct SSA pipeline; else reactor tick loop.

| Code | Condition | Memory Strategy |
|------|-----------|-----------------|
| **A000** | All-const inputs within budget | No runtime loop — `GEP + store` per final value. `loop_engine.rs:emit_precomputed_main` |
| **A005c** | Counter-bounded, any body (pure or non-pure) | Per-field phi loop. One phi per state field. Dual-path: **Path A** (no stores in body) or **Path B** (per-field subset stores for `done:` block). `loop_engine.rs:emit_countable_main` |
| **A006** | Sequential bounded multi-txn | Per-field GEP pre-load, direct SSA loop with phi induction. `loop_engine.rs:emit_ssa_main` |

A005a (struct-SSA insertvalue), A005b (memory GEP counter), and A005d
(memory loop for >8 fields) have been removed. A005c now handles ALL
countable-loop field counts. Chunk allocas (≤15 fields per chunk) let
SROA decompose even 31-field states into scalar phis — zero memory
traffic with Path A.

### 1.3 Counter Phi Structure

The counter phi is the induction variable that drives every counted loop
(A005c). It uses a per-field phi structure:

```llvm
loop_hdr:        ; header
  %cnt = phi i64 [ %init, %pre_phi ], [ %cnt_next, %latch ]
  %x0 = phi float [ %init_x0, %pre_phi ], [ %be_x0, %latch ]
  ; ... one phi per field
  %cmp = icmp slt i64 %cnt, %bound
  br i1 %cmp, label %body, label %done
body:
  ; compute using phi registers — zero memory traffic (Path A)
  ; or GEP+store (Path B)
  br label %latch
latch:
  %cnt_next = add i64 %cnt, 1
  %be_x0 = fadd float %new_x0, 0.0
  ; ... one backedge per field
  br label %loop_hdr, !llvm.loop !N
done:
  ; arena cleanup + optional hoisted prints + ret
```

### 1.4 Pre-extraction

`phi_regs_to_ssa_old()` (`loop_engine.rs:1027-1040`) copies phi register
names into `ssa_old_float_regs` and `ssa_old_int_regs` at the A005c body
start. Subsequent statement emission reads from these caches instead of
GEP+loading from `%State`. This eliminates all memory traffic from field
reads in the hot loop.

When `parallel_safe_body` is enabled, `emit_memory_field_store` does NOT
update these caches after `&` assignments — keeping phi registers for ALL
reads so computations become independent.

### 1.5 Per-Field GEP Loading (Memory Path)

`pre_load_all_fields()` (`loop_engine.rs:431-446`) loads state fields at
tick entry via per-field `GEP`:

```llvm
%gep_X = getelementptr inbounds %State, ptr %state, i32 0, i32 <field_idx>
%X_old = load <ty>, ptr %gep_X, align <N>, !tbaa !<N>
```

Accepts an optional `filter: Option<&HashSet<String>>` for per-field
liveness. When `emit_hoisted_post_loop_prints` calls it, only the fields
in `done_needs_fields` are loaded — avoiding unnecessary GEP+load for
fields the hoisted print doesn't reference.

Identifier expressions read from `ssa_old_*_regs` (populated by
`pre_load_all_fields` or `phi_regs_to_ssa_old`) directly — zero memory
traffic for the hot path.

## 2. Small String Optimization (SSO)

**Feature flag:** `feature_sso_strings` (default false, gated behind CLI)

When enabled, `String` becomes a `{ i64, i64 }` struct instead of a single
heap pointer:

```
Handle layout:
  handle[0] = packed data (≤6 bytes) << 3 | tag (SSO=0b001)  — inline
           or ptrtoint & -8                                    — heap
  handle[1] = byte length (both inline and heap)

Tag bits (lower 3 bits of handle[0]):
  000 = heap pointer
  001 = SSO inline (≤6 bytes stored in handle[0] >> 3)
  010 = static literal (reserved)
  100 = temporary heap (allocated in txn, freed at tick end)
```

### 2.1 State Layout

When SSO is ON, `push_field_type` pushes 2 consecutive i64 slots per
String field (instead of 1). The `field_index_map` entry points to slot 0;
slot 1 is implicitly at index+1. State load/store emits `extractvalue`/
`insertvalue` on the `{i64, i64}` struct.

### 2.2 Literal Emission

Short strings (≤6 bytes) are packed inline:
```llvm
%t0 = or i64 <packed_bytes << 3>, 1   ; data + SSO tag
%t1 = insertvalue { i64, i64 } undef, i64 %t0, 0
%t2 = insertvalue { i64, i64 } %t1, i64 <len>, 1
```

Long strings (>6 bytes) use a stack-allocated buffer with ptrtoint
(no 16-byte heap header — the SSO SSO format doesn't use one).

### 2.3 Concat

When SSO is ON and `a_len + b_len ≤ 6`, both operands are SSO inline.
The concat packs both into a new SSO handle:
```llvm
%a_data = lshr i64 %a_dtag, 3           ; extract inline data
%b_data = lshr i64 %b_dtag, 3
%shifted = shl i64 %b_data, %a_len_8   ; position b after a
%combined = or i64 %a_data, %shifted
%new_tag = shl i64 %combined, 3 | 1    ; new SSO handle
```

When total > 6, allocates raw heap buffer (no header), copies both
sources, null-terminates. Returns heap handle.

## 3. Small Vector Optimization (SVO)

**Feature flag:** `feature_svo` (default false)

Extends the SSO inline-storage pattern to `List<T>`. When SVO is ON and
the type has `op.SVO <~ N` metadata (e.g., `svo <~ 3` on List), the
`List<T>` handle becomes an N+1 slot struct:

```
Handle layout (cap = 3):
  slot[0..cap-1] = element values (i64 each)
  slot[cap]      = (len << 32) | (cap << 32) | 1  (tag bit 0 = inline)

Tag bit 0 of slot[cap]:
  1 = inline (elements in slots 0..cap-1)
  0 = heap (slot[0] = ptrtoint, slot[1] = len, slot[2] = cap)
```

### 3.1 State Layout

`push_field_type` pushes `cap + 1` slots for vector-like types.
The `llvm_type` override returns `{ i64, i64, ..., i64 }` (N+1 slots).

### 3.2 List Literal Emission

Small list literals (≤3 elements) emit inline handles via `insertvalue`:
```llvm
%t0 = insertvalue { i64, i64, i64, i64 } undef, i64 10, 0  ; elem 0
%t1 = insertvalue { i64, i64, i64, i64 } %t0, i64 20, 1   ; elem 1
%t2 = insertvalue { i64, i64, i64, i64 } %t1, i64 30, 2   ; elem 2
%tag = add i64 0, <(3<<32)|(3<<32)|1>                       ; len|cap|tag
%t3 = insertvalue { i64, i64, i64, i64 } %t2, i64 %tag, 3   ; tag slot
```

### 3.3 Indexing

SVO indexing uses a stack array + GEP for dynamic indices (extractvalue
requires constant indices):

```llvm
; Copy inline data to stack array
%arr = alloca [3 x i64], align 8
%slot0 = extractvalue { i64, i64, i64, i64 } %handle, 0
store i64 %slot0, ptr %arr_gep0
; ... (repeat for slots 1, 2)

; Check tag branch
%tag = extractvalue { i64, i64, i64, i64 } %handle, 3
%is_inline = and i64 %tag, 1
br i1 %is_inline, label %inline, label %heap

inline:
  %gep = getelementptr [3 x i64], ptr %arr, i64 0, i64 %idx
  %val = load i64, ptr %gep

heap:
  %ptr = extractvalue { i64, i64, i64, i64 } %handle, 0
  %hgep = getelementptr i64, ptr %ptr, i64 %idx+1
  %val = load i64, ptr %hgep
```

## 4. Precomputation (A000)

When the region analyzer proves the entire program is precomputable within
`--optimize-budget`, `emit_precomputed_main()` (`emit_expr.rs:4448-4485`)
emits a `main()` with **no runtime loop at all**:

```llvm
define i32 @main() {
  %state = alloca %State, align 8
  call void @init_state(ptr %state)
  %gp_counter = getelementptr inbounds %State, ptr %state, i32 0, i32 2
  store i64 50000000, i64* %gp_counter    ; O(1) final value
  ret i32 0
}
```

This is the most extreme memory optimization: **zero runtime memory traffic
because there is no runtime.** Detection at `mod.rs:1243-1260`:
`analysis.region_analyzer.is_fully_precomputable(self.optimize_budget)`.

When the budget is exceeded but no FFI exists in the hot path, the compiler
warns "budget exceeded by composed chain product" and falls through to a
runtime loop. When FFI exists, it warns "FFI calls prevent compile-time
evaluation."

---

## 3. Composed Chain Folding

Chains of reactive transactions that are **all-internal** (no FFI, no
external triggers) have their final counter values stored directly as
O(1) stores inside enum dispatch case arms rather than calling a folded
loop (`mod.rs:1704-1718`):

```llvm
case_trg_1:     ; trigger value = 1
  store i64 10, i64* %counter    ; all-internal: store and done
  ret i32 0
case_trg_2:     ; trigger value = 2
  store i64 20, i64* %counter
  ret i32 0
```

Non-all-internal chains get `emit_fused_composed()` (`emit_toplevel.rs:1221-1231`).

---

## 4. Fused Transactions

`resolve_fusable_pairs()` (`emit_expr.rs:4538-4557`) detects adjacent
reactive transactions with: no async, both reactive, disjoint write sets,
no trigger-gated preconditions. `emit_fused()` (`emit_toplevel.rs:1176-1191`)
concatenates their bodies into a single function with a single
`%State* noalias nocapture` parameter, reducing `reactor_tick` dispatch
overhead.

---

## 5. Dispatch Mode Selection & Memory

`select_optimization_strategy()` (`optimizer.rs:30-46`) is the decision hub.

### 5.1 Sequential Reactor

`emit_reactor()` (`dispatch.rs:8-75`): evaluates all preconditions up front
(`%pr0`, `%pr1`, ...), branches to each txn body in order. No additional
memory beyond `%State`.

### 5.2 Parallel Reactor with `%fired_mask`

`emit_parallel_reactor()` (`dispatch.rs:120-217`): adds `alloca i64` for
`%fired_mask` — a bitmask tracking which fields have been written by
previously-fired parallel txns:

```llvm
%fired_mask = alloca i64, align 8
store i64 0, i64* %fired_mask
; Before each txn: check mask
%fm = load i64, i64* %fired_mask
%ca = and i64 %fm, <write_mask>           ; check conflict
%nc = icmp eq i64 %ca, 0
%can = and i1 %pr, %nc                    ; pre AND no conflict
br i1 %can, label %body, label %skip
; After each txn: update mask
%fm2 = load i64, i64* %fired_mask
%fm3 = or i64 %fm2, <write_mask>
store i64 %fm3, i64* %fired_mask
```

The mask is 8 bytes on the stack. `build_write_masks()` (`dispatch.rs:103-117`)
precomputes bitmasks from `field_index_map`.

### 5.3 Enum Dispatch

When trigger value sets fit within `optimize_budget`, the backend generates
a switch-case main with per-key folded loops. Each case arm shares the same
`%State` alloca. All-internal chains store final counter values directly
(section 3).

### 5.4 Async / Thread Pool

Per-worker `%State*` passed to `async_body_*` functions, each with
`noalias nocapture`. Thread pool metadata via `emit_thread_pool_metadata()`
(`emit_expr.rs:4510-4519`).

---

## 6. Heap Allocation (Dynamic Structures Only)

`malloc` is used only for runtime-sized data:

| Use | Location | Pattern |
|-----|----------|---------|
| List headers (slice results) | `emit_expr.rs:3314` | `@malloc((len+2) * 8)` — 2-slot header + elements |
| Map/Set literals | `emit_expr.rs:3500,3525` | `@malloc((n+2) * 8)` — header + key-value pairs |
| `<-` arrow push | `emit_expr.rs:3572` | `@free(old)`, `@malloc((len+3) * 8)`, `@llvm.memcpy`, store |
| `<-` arrow pop | `emit_expr.rs:3664` | `@free(old)`, `@malloc((len+1) * 8)`, memcpy before/after |
| `<-` arrow discard | `emit_expr.rs:3740` | Same as pop, element not loaded |
| `<-` arrow transfer | `emit_expr.rs:3825` | Combined buffer `(dest_len+src_len+2)*8` |
| Enum variant construction | `emit_expr.rs:563` | Tagged union via `@malloc` |
| String concat | `emit_expr.rs:4764` | `@malloc(header + total_chars + 1)`, memcpy A + B |

### 6.1 Collection 2-Slot Header Format

All heap-allocated collections use the same layout:

```
slot 0: data_ptr (i64) — pointer to first element
slot 1: length (i64)
slot 2..N: elements (i64 each)
```

String constants mirror this format: emitted as `<{ i64, i64, [N x i8] }>`
structs with `data_ptr` pointing to the chars field, making static strings
indistinguishable from heap strings at the pointer level (`mod.rs:1641-1649`).

### 6.2 Embedded Mode Ban

Embedded targets (`.ebv`/`.sebv`) ban all heap allocation. `check_embedded_restrictions()`
(`mod.rs:1059-1099`) warns if any state, let-binding, or expression uses
`Type::String`, `Type::Data`, or any collection type.

## 7. String Concat Optimization

### Detection (`is_string_chain`, `emit_expr.rs:4986-5018`)

Recursively detects if a `+`/Concat expression chain produces a string,
checking: literal strings, identifiers (against type bindings), `Call` results
(against `defn_return_types`), and `Cast` to String/Data.

### Inline Expansion (`emit_inline_concat`, `emit_expr.rs:4728-4836`)

Emits **no runtime library calls**:
1. Mask tag bits (bit 0 = static constant, bit 1 = temporary) from operands
2. Load lengths from header slot 1
3. `@malloc(header_size + total_chars + 1)` — tight packing
4. Write data_ptr, total length into result header
5. `@llvm.memcpy` operand A chars, then operand B chars at offset len_A
6. Null-terminate
7. Check bit 1 of each operand — if set (temporary), `@free` it. Static
   constants (bit 0) and state-owned strings (both bits clear) preserved.
8. Tag result with bit 1 set

## 8. TBAA Metadata

A 6-node TBAA type tree (`mod.rs:448-457`):

```
!0 = !{!"Briev"}        — root
!1 = !{!"Int", !0}      — i64-stored values
!2 = !{!"Bool", !0}     — i1/i8-stored Bool
!3 = !{!"Char", !0}     — i32-stored Char
!4 = !{!"String", !0}   — i8*-stored String
!5 = !{!"Float", !0}    — float-stored Float
```

Annotated on every state field load/store and collection element access
(~80 sites across `emit_expr.rs`, `emit_stmt.rs`, `loop_engine.rs`). Even
though all boxed types are stored as `i64` in `%State`, TBAA lets LLVM
disambiguate accesses by logical type for GVN and load elimination.

## 9. `!range` & `@llvm.assume`

Contracts inform LLVM's optimizer at two levels.

### `!range` metadata (preferred)

For simple `[x < N]` precondition patterns (`emit_toplevel.rs:1093-1119`):

```llvm
%prl = load i64, i64* %gep, align 8, !tbaa !1, !range !{ 0, 100 }
```

LLVM uses this to infer `nuw`/`nsw` on arithmetic, enabling induction
variable strength reduction and loop optimizations.

### `@llvm.assume` fallback

For complex patterns (compound conditions, non-Lt forms,
`emit_toplevel.rs:1110-1117`):

```llvm
%cond = icmp ne i64 %expr, 0
br i1 %cond, label %safe, label %panic
panic:
  unreachable
safe:
  call void @llvm.assume(i1 %cond)
```

The `br ... unreachable` path prevents execution on contract violation.
The `@llvm.assume` constrains the optimizer for downstream passes (GVN,
LICM, SROA). Both together: correctness at runtime, optimization at
compile time.

## 10. Dead-Field Elimination

`apply_field_modes()` (`mod.rs:2622-2696`) runs after the transition graph
is built:

1. **Assign modes**: each field is `Always`, `LazyCached`, or `Never`
2. **Always**: triggers, cell fields, param slots — unconditionally kept
3. **Never**: physically removed from `field_index_map` and `field_types` —
   `%State` struct shrinks
4. **LazyCached**: appended cache slots (one `i64` for cached value + one `i8`
   valid flag per projection target). Computed lazily via `try_cached_projection()`
   (`emit_expr.rs:5213-5272`) — load valid flag → branch → hit loads cache,
   miss computes, stores, sets valid, phi merge.

Driven by `live_fields` from the transition graph (`mod.rs:1344-1346`).

## 11. Projection Fast-Path

`try_projection_fast_path()` (`emit_expr.rs:5023-5208`) emits native LLVM IR
for 45+ `UserDefinedWithArg` operator/type pairs (`Add`, `Sub`, `Mul`, `Div`,
`Eq`, `Ne`, `Lt`, `Le`, `Gt`, `Ge`, `BitAnd`, `BitOr`, etc.):

- **`Type::Int`**: `add`/`sub`/`mul`/`sdiv`/`icmp` + `zext`
- **`Type::Float`**: `fadd`/`fsub`/`fmul`/`fdiv`/`fcmp` + `zext`
- **`Type::Bool`**: `and`/`or`/`icmp eq`/`icmp ne`

No boxing through i64. Called from the projection dispatch at
`emit_expr.rs:2768`.

## 12. No LLVM Struct Types

User-defined structs are never emitted as LLVM `%MyStruct = type { ... }`.
`struct_types` (`mod.rs:661`) stores field metadata for offset arithmetic only.
`FieldAccess` uses raw `getelementptr i64, i64* %base, i64 <offset>`
(`emit_expr.rs:2700-2722`). `StructInstance` allocates `alloca i64, i64 N` and
stores at computed GEP offsets. This avoids LLVM struct-type rigidity and keeps
SROA decomposition trivial.

## 13. Instruction Reordering

`reorder.rs` builds a dependency DAG from statement read/write sets and
applies Kahn's topological sort to group independent statements for
maximum instruction-level parallelism (ILP). Terminators are always placed
last. Bodies with < 3 statements skip reordering. Cycle detection falls
back to original order.

### Kahn's Topological Sort

Kahn's algorithm orders a DAG so every edge goes forward — no statement
appears before something it depends on. For Briev's reorder pass, each
transaction body statement is a node, and edges are **data dependencies**:

| Edge | Name | Meaning |
|------|------|---------|
| `A → B` | RAW (read-after-write) | B reads what A wrote |
| `A → B` | WAW (write-after-write) | Both write the same field |
| `A → B` | WAR (write-after-read) | B writes a field A just read |

The algorithm:

1. Compute in-degree (incoming edge count) for each statement
2. Enqueue all statements with in-degree 0 (no blockers)
3. Pop one, emit it, decrement in-degree of every statement depending on it
4. If any of those now have in-degree 0, enqueue them
5. Repeat until the queue is empty — the emission order is the result

If the queue empties before all statements are emitted, a cycle exists
and the pass falls back to the original order. Otherwise the result is a
schedule where independent statements (no connected edges) appear in
parallel-friendly groups — LLVM's scheduler can then fill execution ports
simultaneously.

### Comparison: Briev vs Forth

This is nearly the opposite of how Forth sequences operations:

| Forth | Briev |
|-------|-------|
| Data flows through implicit stack. Programmer sequences words manually; stack order *is* the data flow. | Data flows through explicit SSA registers. Compiler builds a dependency DAG, then reorders. |
| Sequence is the *constraint* — stack position defines which value an operator consumes. | Sequence is the *output* — dependencies were already resolved in the DAG. The linear emit is just one valid schedule. |
| ILP requires the programmer to manually stack-juggle. | ILP comes from automatic reordering of independent operations. |
| No analysis — the programmer *is* the compiler. | Full dependency analysis — the compiler *is* the scheduler. |

A better analogy than Forth: Briev's reorder pass is like a
**superscalar processor's out-of-order scheduler**. It takes a sequential
program, builds a data-flow graph, then emits a new sequence that respects
all dependencies while maximizing distance between independent operations.
Forth never has the graph — its sequence *is* the only representation.

### Comparison: Microsoft Profile-Guided Basic Block Reorderer

Microsoft's PGO Basic Block Reorderer (late-90s/early-2000s, used in
the Windows NT kernel and Visual C++ linker) solved a related but distinct
problem: given execution frequency data from profiling runs, reorder the
basic blocks within a function so that hot paths fall through linearly
and cold paths branch out-of-line. The goal was **I-cache locality** and
**branch prediction** — keeping the common case compact and contiguous.

Both reorderers share the premise that *"the programmer's linear sequence
is not optimal; the compiler can pick a better one"*, but the optimization
domains differ:

| | Microsoft PGO Block Reorderer | Briev Kahn sort |
|---|---|---|
| **Input** | Profile data (execution frequency from real runs) | Static data dependencies (RAW/WAW/WAR) |
| **Unit** | Basic blocks within a function | Statements within a transaction body |
| **Goal** | I-cache locality + branch prediction (memory hierarchy) | ILP — group independent ops for superscalar execution |
| **Technique** | Weighted CFG placement driven by edge frequencies | Topological sort of dependency DAG |
| **Effect** | Hot path falls through; cold path is out-of-line | Wider reservation stations, more µop parallelism |

One optimizes **which blocks live next to each other in memory**; the
other optimizes **which instructions can execute in parallel**. The shared
idea — that the compiler should reorganize the programmer's sequence
based on richer information — applies at both granularities.

## 14. SLP Hazard Analysis

`hazard.rs` prevents SLP vectorization when register pressure would exceed
hardware capacity:

- `compute_peak_live_floats()` — interval analysis for peak register demand
- `target_hardware()` — maps target to (register_count, vector_width):
  AVX512 = 32/16, AVX2 = 16/8, NEON = 32/4, SSE = 16/4
- Disables SLP when peak demand ≥ available registers, or when
  ops-per-field ratio < 1.5 (too many shuffles for too few ops)
- `optimal_unroll_factor()` selects 1, 4, or 8 based on pressure

## 15. Native Type Mapping

`TypedRegister::llvm()` (`mod.rs:179-188`) maps each Briev type to its
native LLVM type:

| Briev | LLVM |
|-------|------|
| `Bool` | `i1` |
| `Char` | `i32` |
| `Int` | `i64` |
| `Float` | `float` |
| `String` | `i8*` |

This avoids boxing everything to `i64`, enabling native register operations.
Float register caching (`emit_toplevel.rs:166-189`) prevents redundant
`trunc`+`bitcast` sequences for boxed→native float conversion.

## 16. Constant Deduplication

Constant globals are deduplicated by value (`mod.rs:1538-1627`). Identical
constants map to the same global via `@alias`, reducing cache line pressure.

---

## 17. GPU Memory Model

When a `#gpu`-annotated transaction is extracted, the memory model shifts
fundamentally — there is **no `%State` alloca**. Instead, `emit_spirv_module()`
(`gpu.rs:357-446`) emits a `spir_kernel` function with storage buffers:

```llvm
define spir_kernel void @kernel(i8* nocapture readonly %in_buf,
                                i8* nocapture %out_buf, i64 %N)
```

- **`%in_buf`**: read-only buffer (state at tick start)
- **`%out_buf`**: write buffer (state after tick)
- **`%print_buf`**: optional I/O buffer (when `print_int#` exists)
- **Global work-item ID**: `%gtid = call i64 @_Z13get_global_idj(i32 0)`
- **Field access**: `getelementptr i8, i8* %base_in, i64 <offset>`

Shared memory uses `addrspace(3)` globals (`gpu.rs:396-402`):

```llvm
@shared_buf_0 = internal addrspace(3) global [256 x i64] zeroinitializer
```

Memory eligibility (`check_eligibility`, `gpu.rs:54-122`) restricts GPU
kernels to Int, Float, Bool, Char — no strings, structs, enums, or
collections. SPIR-V compilation via `llc --mtriple=spirv64-unknown-unknown`
(`gpu.rs:1038-1071`).

---

## 18. Reactive Dirty-Flag System (trg `step()`)

`emit_trg_step()` (`loop_engine.rs:1299-1441`) emits a `@step()` function
that implements the reactive dirty-flag architecture:

```llvm
define void @step(ptr noalias nocapture %state, i64 %dirty_in) {
  %dirty_slot = alloca i64, align 8
  store i64 %dirty_in, i64* %dirty_slot

  ; Volatile-load all triggers (liveness anchor)
  %gtrg = getelementptr %State, ptr %state, i32 0, i32 <trg_idx>
  %ltrg = load volatile i64, i64* %gtrg
  store volatile i64 %ltrg, i64* %gtrg

  ; For each non-trg variable in topological order:
  %ld = load i64, i64* %dirty_slot
  %and = and i64 %ld, <dep_bitmask>
  %cmp = icmp ne i64 %and, 0
  br i1 %cmp, label %recompute, label %skip

recompute:
  %gdep = getelementptr %State, ptr %state, i32 0, i32 <dep_idx>
  %ldep = load i64, i64* %gdep
  store i64 <new_val>, i64* %gdep
  br label %skip

skip:
  store i64 0, i64* %dirty_slot           ; clear mask
  ret void
}
```

Memory impact: one `alloca i64` per `step()` call, plus `load volatile`/
`store volatile` on every trigger field every tick. This ensures liveness
and correctness at the cost of barrier instructions preventing LLVM from
optimizing trigger reads.

The event loop (`emit_trg_event_epoll_wait`, `loop_engine.rs:1446-1555`)
calls `epoll_wait`, reads per-trigger data, sets dirty bits, then `step()`.

---

## 19. Optimization Directives

`directive.rs` resolves `#gpu`, `#inline`, `#unroll`, `#vectorize`
directives into `DirectiveEffect` values. Memory impact:

- **`#gpu`**: shifts from `%State`-on-stack to SPIR-V storage buffers
  (section 17)
- **`#inline`** / **`#unroll`** / **`#vectorize`**: emit `!llvm.loop`
  metadata affecting LLVM's SROA, SLP, and mem2reg behavior

---

## 20. Arena Allocation

**Status:** Implemented (2026-06-23) — three phases complete.

Phase 1 replaced per-operation `@free(@malloc(...))` in collection and
string operations with a per-scope bump arena. Phase 3 extended this to
keep arena pages alive across loop/ticks (pointer reset instead of free).
Phase 2 added contract-driven preallocation: when a loop bound is known,
the collection buffer is preallocated at full capacity, and `<- push`
writes directly without allocation or memcpy.

### Phase 1: Per-Tick Bump Arena

Every loop/tick body allocates a 64KB arena at entry (mod.rs:1121-1144,
loop_engine.rs:657,726,807). All `<- push/pop/discard/transfer`, string
concat, slice, map/set, and enum allocations use `emit_arena_alloc()`:

- **Arena active** (inside any loop/tick scope): bump-allocate from arena.
  Overflow triggers `@realloc` (grow 2x, min 64KB). No per-operation free.
- **Arena inactive** (standalone callable txns, defns): fall back to `@malloc`.

`emit_arena_alloc()` emits the inline bump sequence (load ptr, compute new
pointer, overflow check, phi-merge hit/grow, store new ptr). The `@realloc`
path is rarely exercised — 64KB accommodates typical per-tick patterns.

Files: `mod.rs:1102-1120` (emit_arena_alloc), `mod.rs:1121-1144` (init),
`mod.rs:1165-1175` (fini), `emit_expr.rs` (12 call sites).

### Phase 2: Contract-Driven Capacity Preallocation

When a bounded loop (e.g., `[i < N] { &list = list <- i }`) is detected
by the foldable analysis, the compiler preallocates a single full-size
buffer at loop entry and records the capacity in `field_prealloc_info`.

The emission sites are:
1. **Loop entry** (emit_folded_main, emit_folded_memory_main): calls
   `emit_prealloc_for_body()` which scans the body for `<- push` targets,
   allocates `(bound+2)*8` bytes per target from the arena, initializes
   the 2-slot header (data_ptr + length=0), stores the buffer to the
   state field, and records (capacity_reg, buf_i64) in the map.
2. **`<- push`** (emit_expr.rs ArrowMut::Push): checks `field_prealloc_info`.
   If found and `len < capacity`, writes the element directly at
   `buf_i64[2 + old_len]`, increments `buf_i64[1]`, stores buffer ptr to
   state. No allocation, no memcpy, no free — O(1) push.

This transforms bounded-list-building loops from O(N²) element copies
(1+2+...+N) to O(N) (N direct stores). The memcpy at each iteration was
the hidden quadratic cost — now dead.

Only append-style pushes (`ArrowDir::Push` without prepend) are optimized.
Prepend still follows the normal arena path. If capacity is exceeded
(contract violation during loop), the normal arena path handles overflow.

Files: `mod.rs:1106-1150` (emit_prealloc_for_body), `mod.rs:1151-1202`
(collect_push_targets), `emit_expr.rs:3575-3625` (push fast path).

### Phase 3: Cross-Tick Arena Pool

`emit_arena_reset()` (mod.rs:1155-1165) replaces `emit_arena_fini()` at
loop/tick boundaries. Instead of `@free` + arena clear, it rewinds the
bump pointer to `arena_base`. All allocated pages stay live, zero system
round-trips. The arena is freed once at program exit via `emit_arena_fini()`.

This flat `arena_base → arena_ptr` reset makes subsequent ticks with
similar allocation patterns bypass `malloc`/`mmap` entirely. The three
`alloca i8*` slots (ptr, end, base) persist for the program's lifetime.

Files: `mod.rs:1155-1165` (emit_arena_reset), `loop_engine.rs:667,774`
(loop exit), `loop_engine.rs:1044` (program exit).

---

## Summary

| Technique | File:Line |
|-----------|-----------|
| `%State` alloca (stack) | `loop_engine.rs:553,606,678,1285`; `emit_toplevel.rs:1374` |
| `noalias nocapture` on `%State*` | `mod.rs:416-430`, `emit_toplevel.rs:710,1124,1182`, `dispatch.rs:26,139`, `loop_engine.rs:1306` |
| Pre-extraction (float/int fields) | `loop_engine.rs:212-246` |
| Pre-load all fields (GEP) | `loop_engine.rs:431-446` |
| Per-field phi loop (A005c) — Path A (zero stores) / Path B (per-field subset) | `loop_engine.rs:1119-1260`; `emit_stmt.rs:45-104` |
| Counter phi (per-field induction) | `loop_engine.rs:958-1022,1065-1114` |
| Native backedge (no store reload) | `loop_engine.rs:1088-1114`; `emit_stmt.rs:62-63,80-81` |
| Pure counter fold (A001) | `loop_engine.rs:1282-1292` |
| SSA register pipeline (A006) | `loop_engine.rs:678-860` |
| Precomputation (A000) | `emit_expr.rs:4448-4485`; `mod.rs:1243-1260` |
| Composed chain folding (all-internal) | `mod.rs:1704-1718` |
| Fused transactions | `emit_expr.rs:4538-4557`; `emit_toplevel.rs:1176-1191,1221-1231` |
| Sequential reactor dispatch | `dispatch.rs:8-75` |
| Parallel reactor (`%fired_mask`) | `dispatch.rs:103-217` |
| Dispatch mode auto-selection | `optimizer.rs:30-88` |
| `malloc` for collections | `emit_expr.rs:3314,3500,3525` |
| `<-` arrow push/pop/discard/transfer | `emit_expr.rs:3546-3890` |
| Enum malloc | `emit_expr.rs:563` |
| String concat inline | `emit_expr.rs:4728-4836` |
| `is_string_chain()` detection | `emit_expr.rs:4986-5018` |
| TBAA tree | `mod.rs:448-457` |
| `!range` metadata | `emit_toplevel.rs:1093-1119` |
| `@llvm.assume` (non-range fallback) | `emit_toplevel.rs:1110-1117` |
| Dead-field elimination | `mod.rs:2622-2696` |
| Cache slots (Hot Dual) | `emit_expr.rs:5213-5272` |
| Projection fast-path (45+ pairs) | `emit_expr.rs:5023-5208` |
| No LLVM struct types (raw GEP) | `emit_expr.rs:2700-2722` |
| Instruction reordering (ILP) | `reorder.rs` |
| SLP hazard analysis | `hazard.rs` |
| Native type mapping | `mod.rs:179-188` |
| Float register caching | `emit_toplevel.rs:166-189` |
| Constant deduplication | `mod.rs:1538-1627` |
| GPU memory model (SPIR-V buffers) | `gpu.rs:54-122,357-446,1038-1071` |
| trg dirty-flag `step()` | `loop_engine.rs:1299-1441,1446-1555` |
| Optimization directives | `directive.rs` |
| Arena allocation — per-scope bump | `mod.rs:1102-1144` |
| Arena allocation — inline bump-alloc | `mod.rs:1102-1120` |
| Arena init (64KB) | `mod.rs:1121-1144` |
| Arena reset (cross-tick pool, Phase 3) | `mod.rs:1155-1165` |
| Arena fini (program exit) | `mod.rs:1165-1175` |
| Preallocation scan + buffer init (Phase 2) | `mod.rs:1106-1150` |
| Push fast path (capacity-aware, Phase 2) | `emit_expr.rs:3575-3625` |
| Arena wired into folded loops | `loop_engine.rs:657,667,726,774` |
| Arena wired into reactive ticks | `loop_engine.rs:807,1044` |
| Arena wired into enum dispatch | `loop_engine.rs:1192` (init), 1297,1331,1387,1441 (fini) |
| Multi-txn SSA preallocation | `loop_engine.rs:887-897` |
| Arena wired into reactor tick (inline bodies) | `dispatch.rs:50,61,72,82,217,271` |
| Inline txn body helper | `dispatch.rs:294-326` |

---

## Memory Allocation Decision Tree

The following flowchart shows how the compiler selects an allocation strategy
for any given program. The decisions are made at compile time based on contract
analysis, not at runtime.

```mermaid
graph TD
    P[Program enters codegen] --> A{All inputs const + within budget?}
    A -->|Yes| A000["A000: Precompute<br>O(1) final store, zero runtime alloc"]
    A -->|No| B{Counter-bounded?}

    B -->|Yes| D{Body structure}
    D -->|Pure counter, const bound| A001["A001: store + ret<br>No collection ops, no arena needed"]
    D -->|Anything else| A005c["A005c: Per-field phi loop<br>Dual-path: zero stores (A) or per-field subset (B)<br>arena for any collection ops"]

    B -->|No| C{Multi-txn all-pure?}
    C -->|Yes| E[Folded multi-txn: per-txn folded loops + arena]

    C -->|No| F{Sequential bounded multi-txn?}
    F -->|Yes| G["A006: SSA register pipeline<br>arena + prealloc if bound known"]

    F -->|No| H{Enumerable triggers?}
    H -->|Yes| I["Enum dispatch: switch-case main<br>arena + prealloc if bound known"]

    H -->|No| J["Reactor tick loop: sequential or parallel<br>inline txn bodies + shared arena"]

    D -->|converges to arena check| K
    E -->|converges to arena check| K
    G -->|converges to arena check| K
    I -->|converges to arena check| K
    J -->|converges to arena check| K

    K{Within arena scope, body has collection op?}
    K -->|Yes, push| L{Bound known from contract + not prepend?}
    L -->|Yes| M["Phase 2 fast path<br>Prealloc (bound+2)*8<br>Write direct, no alloc, no memcpy<br>O(1) per push"]
    L -->|No| N["Normal arena path<br>bump_alloc + memcpy<br>O(N) per push"]

    K -->|Yes, other op| O{Collection operation?}
    O -->|Pop or discard| N
    O -->|Transfer| N
    O -->|String concat| N
    O -->|Slice, map, set| N
    O -->|Enum variant| N

    K -->|No collection ops| S

    N --> P{Arena active?}
    P -->|Inside loop, tick, or txn body| Q["bump_alloc:<br>load arena_ptr,<br>GEP new_ptr,<br>overflow -> realloc 2x,<br>store new_ptr back"]
    P -->|Standalone callable txn or defn| R["@malloc + @free<br>per operation"]

    M -->|path chooses final alloc| S
    N -->|path chooses final alloc| S
    R -->|path chooses final alloc| S

    S[Scope boundary: loop exit, tick end, or program exit]
    S -->|Loop / tick exit| U["arena_reset<br>ptr = base, memory stays live<br>cross-tick pool (Phase 3)"]
    S -->|Program exit| V["arena_fini<br>call @free(arena_base)"]
    S -->|Standalone fn return| W[Memory freed naturally via @free]

    style A000 fill:#1a5,color:#fff
    style A005c fill:#1a5,color:#fff
    style M fill:#1a5,color:#fff
    style U fill:#55b,color:#fff
    style V fill:#55b,color:#fff
```

### Key

| Color | Meaning |
|-------|---------|
| **Green** | Optimal path — zero or minimal allocation overhead |
| **Blue** | Arena-scoped — memory is reused, not freed |
| **White** | Normal path — may use `@malloc`/`@free` |

### When arena is inactive

Standalone callable txns and defns (no loop to scope the arena) use
the traditional `@malloc` + `@free` per operation. This is correct but
not optimized — these paths are single-shot and don't benefit from
arena reuse. If a callable txn is hot, it should be refactored as a
reactive txn with a contract-proven bound to enable arena + preallocation.

## Proof-directed call regions (2026-11-04)

`analysis/reclamation.rs` derives a separate allocation-identity graph for each
candidate callable. Its incoming storage is borrowed; allocations made during
that invocation have distinct identities even when an earlier caller used the
same allocation site. Copy, projection, raw memory, return and call constraints
reach a fixed point across recursive edges. Generic bodies use the same concrete
specialization identity as codegen (`analysis/generic_specialization.rs`).

The graph's points-to, raw-memory and named-field sets use exact sparse words
(`analysis/reclamation/node_set.rs`, 2026-11-09). Each ordered page holds four 64-bit words. Union ORs words and reports
whether any fact was added. Sparse high node IDs do not allocate empty intervening words. Iteration
remains ascending and deterministic. The finite fixed-point solver, scalar
constant lattice and conservative escape classification are unchanged. This
representation removes per-fact tree insertion from repeated dense unions; it
does not cap facts or stop solving early. Differential tests compare all memory
facts with the original element-wise transfer rules, and Kani checks word union
and sparse iteration. Replace only with an exact representation preserving those
invariants.

The AST sweep and HIR worklist share the same
[ownership memory](../../src/analysis/reclamation/storage/identities.rs).
Each root has raw, named and aggregate facts. Loads select the aggregate.
Field reads select raw facts and the matching named slot. The epoch filter
applies to the root before selection. Writes invalidate the changed slot
and its aggregate before notifying readers. Seeding invalidates raw and
aggregate identities. Cloning copies only facts, and solving starts and
ends with no retained identities.

On 1 January 2027 the [field lookup experiment](../plans/2026-12-31-233751-wide-ownership-attribution.md)
moved named identities into sparse columns. One wide read asks for at
most one field name. Resolve that name once, then look up each root
in its column. A column requires at least one live shared identity.
The [bounded miss cache](../plans/2027-01-01-031534-field-misses-retries-contract-scopes.md)
retained empty contributions only beside live shared identities. This
left many repeated misses when the budget filled or a field lacked a
shared representative. The [presence experiment](../plans/2027-01-01-090616-guarded-arms-and-presence.md)
replaces those negatives with a sparse set of roots per populated field.
Each page witnesses at least one nonempty root and field pair. Neither
an empty write nor an absent read allocates a page. Growth marks the
root permanently because ownership facts only grow. Clones copy the
index with the facts. Clearing identities leaves it intact. An absent
bit skips only the named slot. Raw writes still contribute separately,
and the reference retry reads the underlying maps directly.

The [sparse profile](../plans/2027-01-01-101534-compound-guards-and-sparse-fields.md) shows
why the number of populated pairs alone cannot predict cost. With
4,096 pairs, the same index used 16 pages for one shared name and
4,096 for distinct names. A membership test buys nothing when every
selected root contributes. Measure the distribution before changing
representation. The [ordered page trial](../plans/2027-01-01-110305-literal-patterns-and-page-cursors.md)
matched all reference unions. Balanced repeats improved one application
root but slowed the other. Keep exact binary search for membership.

The [wide read profile](../plans/2027-01-01-120814-range-proofs-and-read-costs.md)
places the largest measured cost between slot selection and union.
This includes fetching source facts, checking existing identities,
admitting new ones and suppressing repeated contributions. A named
read also visits raw slots. Its total cannot isolate field-map costs.

Raw and aggregate identities stay directly indexed by root. A cached identity can skip loading the
source value only if its exact representative already contributed during
this read. Debug builds recheck equality. Never use hash iteration order
to select facts. An uncached probe consults the original storage.

On wide reads, a slot containing multiple pages may share an immutable
representative with another slot after exact equality of the ordered pages
and population. Cardinality, page count and first member jointly
select a bucket for admission and release. They never establish equality. Each representative
contributes once per read because set union is idempotent. Serial rollover
clears all visit marks. Releasing the last slot removes its representative
and clears its pages. There are at most eight representatives per bucket
and at most as many retained pages as graph nodes. The limits bound work
and memory without limiting facts. On refusal, discard the partial result and
retry the original union over all selected inputs.
Sparse fallback replays every selected slot. The page counter includes
work attempted before a dense retry. See the
[qualification record](../plans/2026-12-31-213357-shared-ownership-identities.md).

Proof-directed regions originally targeted hosted native Linux x86-64
executables and now also cover wasm32 web builds. Library, shared-library,
embedded and existing arena paths keep their existing lowering. A scope is eligible only if no owned allocation reaches a returned
value, incoming storage or an unclassified consumer. Owning result images remain
with their caller. Global escapes and unknown effects suspend inheritance;
`keep` remains a lifetime constraint. Conservative reasons remain queryable in
`ReclamationPlan`; an absent proof is never permission to release a handle.

Private region records track actual malloc results rather than type-shaped
handles. Thus static/borrowed payloads and caller destination images never enter
the owned-allocation list. Explicit free removes a record, realloc updates it,
and failed realloc preserves the original record. A separate active-scope chain
allows explicit releases of older allocations even while tracking is suspended.
The source/runtime allocator ABI is unchanged. Reclamation occurs at proved call
exits after all in-scope aliases; it does not depend on helper or type names.

The LLVM consumer preserves parameter ABI and target/inlining attributes while
invalidating stale memory-effect promises. It rewrites allocator instructions,
never string data or inline-assembly text. The platform borrowing syscall table
is in `config/memory-effects.toml`; unknown interfaces remain conservative.

Native safety fixtures cover returned/late-used aliases, recursive and nested
enum payloads, borrowed static strings, caller-held fields and early exits.
Runtime bookkeeping is independently checked under Valgrind at O0 and O3/LTO.
Collector memory readiness is a separate required gate; these architectural
rules alone are not a claim that the application memory gate passes.

### Closed-call ownership (2026-11-11)

Boundary storage is not empty: each root analysis seeds its incoming parameters
and globals with an external-heap summary self-edge. Any chain of field/raw
loads retains that boundary provenance, so publication through a nested incoming
handle cannot license reclamation on return. Local allocations have no such
self-edge and keep precise field maps. This distinction corrects the withdrawn
PR #90's premature-free proof; see `reclamation_incoming_storage.bv`.
Source entry-node names are removed from `closed_regions` along with ordinary
callable regions; the existing separate main-entry proof controls initialization.

Memory-fact primitives live in `analysis/reclamation/storage.rs`; both the graph
solver and the Kani harness use them. The compositional proof checks the external
self-edge, either field/raw projection, another load and payload publication on
a two-root heap. The storage rules are generic over an exact-set interface:
production uses NodeSet, while the bounded proof uses one word with the same
production word-union and iteration primitives. It does not formally verify
the B-tree backing NodeSet, the fixed-point scheduler or type registry. Sparse
set refinement is covered by differential tests, and full graph integration
by frontend/native regressions.

`ReclamationPlan.closed_regions` strengthens an existing nonrecursive region
proof. Its allocation set follows the complete call closure, including barrier
callees, and none of those identities may reach the region's return, incoming
storage, globals or external escape roots. A region whose closure performs no
collection growth and reaches no barrier is not marked closed (the ordinary
proof already suffices). Callables that grow a collection (`<-`) are tracked so
their runtime resize helper — a barrier that suspends the enclosing region — is
accounted for.

Two frontend gaps are closed so the proof is sound. `<-` models its fresh
backing store as an allocation of the current callable, stored through the
handle (matching the helper's escape behavior without importing the helper's
copy of the old contents). 2026-11-12: that backing store is recorded as
*container storage*, not as a stored element. `Constraint::Load` (index, deref,
foreach) excludes container-storage proxies, so reading a scalar element yields
only the element value; the proxies remain in `memory`, so `root_contents` and
`reachable` still keep a container's storage alive whenever the container itself
escapes. Before the split, a scalar element read inherited its container's
storage provenance, the container's owner became an escape barrier, and the
frame was suspended without reclaiming the storage (the load-harness collector's
per-sample leak). `container_storage` is the sole exclusion set; add any future
storage-only relation to it rather than to `memory`. Intrinsic helper effects enter the graph through the
shared `intrinsic_helpers` registry: every helper body joins the intrinsic's
call closure (so its allocations and escapes are modeled) and the helper result
feeds the intrinsic result. A helper whose body is unavailable rejects closed
ownership. Intrinsic arguments are **not** fed into helper parameters: the
registry has no positional ABI mapping, and a union across helpers crossed
type-incompatible sinks — a printed String reached the byte-level
`stdout_byte`, whose body stores its parameter into the global stdout buffer,
falsely escaping the value (#218). Entering each helper with opaque inputs
keeps the persistent-output-buffer publication (so a region that prints is not
closed) without inventing cross-type aliases.

The LLVM consumer pushes a separate private closed-owner record beside the
ordinary three-pointer frame. Allocation adoption selects the nearest closed
owner even while ordinary inheritance is suspended, so barrier-descendant
allocations and retired intermediates are owned and freed at the closed region's
exit. Ordinary nested scopes also adopt into the closed owner; an independently
closed child becomes the nearest owner until its exit. Explicit free/realloc
still search the active frame chain. Both normal exit and program-end unwind pop
closed records before their stack storage expires. Ordinary frame layout and
suspend/restore behavior are unchanged. Removing closed-region selection
restores ordinary conservative region behavior.

Field constraints keep independent object members and enum variant payloads
separate. Runtime reflection evaluates its receiver, so definition liveness must
include calls beneath that receiver before deriving ownership. Syscall borrowing
requires an exact number: a known literal mixed with an unknown value or used in
arithmetic is not evidence that the resulting number names a borrowing interface.
The constant lattice propagates uncertainty as well as known alternatives.

2026-12-11 (op-name borrowing): the same predicate applies to the portable
spelling. `SysCall#("Read", …)` carries no number inside the analysis — the number
is a target fact resolved at codegen (`resolve_syscall_number`) — so the walker
decides by op name, where the quoted literal still exists, against the
target-neutral `borrowing_ops` list in `config/memory-effects.toml`, and emits
`Constraint::BorrowingSyscall`, which retains nothing. Borrow-only-ness is a
property of the operation (`read` is 0 on x86_64 and 63 on aarch64), so one list
serves every target and no per-arch table enters the analysis; the numeric list
under `[linux_x86_64]` remains the disclosed escape hatch with unchanged
verdicts. Before this, every named syscall fell back to capturing because the
quoted literal has an empty constant set: the buffer's `Alloc#` was never
arena-materialised and one 4 KiB unit leaked per call (BUGS.md 2026-12-11). The
table, its loader and the verdict are shared with the HIR lane — one
implementation, not a mirrored copy.

Recursive functions inherit enclosing scopes rather than receiving a return
epilogue that would prevent tail-call elimination. Proved nonrecursive scopes
retain their frames in separate `noinline` calls. A generated-IR A/B established
that inlining the TLS-visible frame causes linear stack growth; retire this
restriction only with a consumer that preserves bounded tail execution. Clone
memory-effect attribute groups without changing pure functions, reserve every
referenced group ID, and preserve quoted attribute values. Group 15 is explicitly
defined as potentially trapping, read/write code; it cannot promise `norecurse`.

The sole reactive node's proof maps to the compiler-owned process driver,
independently of its source name. Multiple reactive nodes do not license this
entry scope. An explicit program-end marker drains active scopes after evaluating
the exit value.

With closed scalar initializers the entry frame owns from the start of main.
When a process-global initializer is a direct allocation and the #254 ownership
proof shows no `consume` or unannotated object-pointer foreign boundary can
retain it, the entry frame also owns from the start of main and reclaims those
initializer allocations on the managed exit. Otherwise main suspends its empty
frame until state initialization, bootstrap, and driver preallocation have
finished. The entry proof then applies to the reactor body. An early return still
balances the frame. A driver without an explicit end-of-initialization boundary
keeps the frame suspended. Unannotated object-pointer foreign parameters reachable
from process-global initializer storage are diagnosed at the call site rather
than guessed; `borrow` permits reclamation and `consume` excludes the storage.
The #254 proof is mirrored in both the AST and HIR reclamation plans and checked
by the parity gate.
Reactor pre/postcondition expressions participate in the graph because their
calls execute in the same driver as the node body. Global binding types come
from declarations, so ordinary scalar state tests retain their proved effects.

On the hosted Linux x86-64 SSA driver, a counted entry loop may retain one batch of
allocations for a newly constructed local object's sole pointer field. The
iteration graph treats its old field value as a distinct input. The optimization
requires a write-only receiver, no escaping loop locals, and no publication
through global storage or another incoming argument. Unknown store addresses,
system calls, and unclassified callees prevent this proof. At the backedge the
runtime checks whether the published pointer is an allocation in this batch.
A match keeps the entire new batch, including any nested payload, and releases
the previous one. Otherwise both batches stay live. The final batch rejoins
the process frame when the loop ends.

`Malloc#` and hosted `Alloc#` share allocator emission and provenance bookkeeping.
Their handles and remaining-size metadata use the target pointer width; only
the allocator's size argument widens to its existing ABI. This prevents a
wasm32 pointer-typed register from containing an undeclared i64 result.

Non-scalar pointer slots use target-width handles. Store adaptation consumes
recorded physical register types or casting-graph resolution, including values
widened at member-call boundaries. A generic parameter's spelling cannot prove
its physical width; it must not bypass the normal narrowing conversion.

Native encoding conversions may allocate in the C provider. Its default copy
returns fresh string storage. The frontend models the copy and the LLVM emitter
marks the owning result. Region lowering registers that actual pointer before
its first use, with the same bookkeeping and allocation-failure behavior as
malloc. A registered encoding override invalidates a default-provider proof.
Raw address casts retain the original allocation identity.

## Synchronous entropy buffer lifetime (2026-11-06)

Linux x86-64 getrandom (318) writes its caller buffer synchronously and never retains it, including partial/error returns and dynamic flags. Missing configuration classified a local entropy buffer as externally retained. Add 318 to synchronous_borrowing; unknown syscalls stay conservative. Regression: dynamic flags remain borrowed while syscall 999999 remains an escape.

## Trait-default ownership effects (2026-11-06)

Ownership analysis omitted trait default bodies and concrete free-call member resolution. Calls through Self-specialized defaults were treated as unsupported even when every concrete callee only borrowed its input. Register defaults after ordinary definitions, specialize return shapes, and resolve concrete free calls with top-level precedence. Regressions cover chained and free defaults plus capturing concrete overrides.

## Tuple field ownership provenance (2026-11-06)

Tuple construction and destructuring merged unrelated fields. A scalar/string key inherited pointer contents from its paired value, making a synchronous send appear to publish the entire graph. Preserve index-labelled tuple fields through construction, let destructuring, and tuple patterns; raw memory loads remain conservative. Regressions exercise safe unselected fields and genuinely escaping selected/raw fields.

## Non-escaping tuple frame placement (2026-12-23)

The reclamation walkers now register generic member methods and member
transactions as synthetic callables, specializing owner and method type
parameters through the same concrete identity used by codegen. This lets an
argument such as `m.insert((i, i * 2))` be analyzed through the callee body
instead of being conservatively captured as an unknown call.

After each owner's fixed point, `TuplePlacementPlan` records every tuple
allocation that is unreachable from that producer owner's frame-exit and
external roots: globals, external captures, returned values and incoming
parameters. A tuple reaching an opaque call boundary (top-level, foreign or
intrinsic call; concrete member methods are inlined) also stays heap-backed,
as does a tuple created inside a `foreach` loop, because an unoptimized
iteration-local `alloca` would otherwise grow the stack. HIR emission consumes
the per-expression fact. AST-only emission paths (the countdown loop engine
and inlined member bodies) lack a HIR expression id at that seam and consume
an owner-wide fact that is true only when every tuple allocation for every
specialization of the owner is safe. Proven sites materialize with an aligned
stack `alloca`; every other tuple keeps the heap/region allocation. The escape
graph remains the sole authority; the backend does not re-derive alias or
lifetime proofs.

For storage published through an incoming receiver, the AST and HIR walks
record the parameter position of each receiver and the corresponding arguments
at call sites. Forwarding composes across calls until the receiver sets stop
changing. A scalar argument forwarded alongside a local receiver therefore
leaves the caller's allocation region active. A receiver passed through an
incoming projection retains the publication barrier. The separate escape
analysis still determines whether a local actually survives its caller.

## Optional `Alloc#` source and scalar-projection release (2026-12-04, #221/#220)

The reclamation walk modelled `Alloc#`/`Malloc#` as a one-argument intrinsic
and marked any other arity `unsupported`. The stdlib's explicit-source form
`Alloc#(need, Malloc)` (`coll_alloc`, `coll_resize`) therefore unclassified
its enclosing callable, and `unsupported` propagates up every caller's call
closure — `coll_resize`, `coll_arena_begin` and the whole TUI render path were
never classified, so `tui_draw` lowered as INHERIT under the `tui_*` barriers
(no active region; `region_malloc`/`adopt` degrade to untracked `malloc`).
Both walks now accept one or two arguments; only a missing or three-plus form
is unmodeled — the same precedence `analyze_arena_need` gained in #221.

Separately, a proven-fresh call used only as the receiver of a scalar
projection (`build(k)::Length`, `xs::Count`) is read and dropped in one
statement with no local for the scope sweep. `hoist_scalar_reflect_owner`
binds the receiver, reads the projection into a second local, and releases the
receiver before the enclosing statement (including `term`/tail). Freshness is
the per-callable `fresh`/`ok_fresh` fact; scalar-ness is the reflector-name
family the walk already treats as non-aliasing. A borrow-returning call is
never bound. Reclaiming the builder struct images allocated under the
transcript-publishing barriers is a separate, open transfer problem.

A function whose result is a fresh owned pointer (`String`/`Ptr`) is a
**transfer region** when the reclamation graph proves a closure-owned
allocation reaches the return and is not a `container_storage` backing. The
region frees its internal allocations at exit and calls
`__briev_region_transfer` on the returned pointer before leaving: the value's
record is re-homed into the parent frame, so the caller's region owns it (or
the value is returned untracked when the caller has no region). This lets a
`String` producer reclaim its builder/buffer internals without freeing the
value it hands back. `ReclamationPlan.transfer_returns` carries the set; it is
always a subset of `regions`. Barriers (functions that publish into the
transcript or a global) are not transfer regions — their transients remain
untracked until escape-partitioned region ownership exists.

## Escape-partitioned ownership (2026-12-04, #221)

A callable that is a transfer region in its **own** root is no longer demoted to
a barrier by another root's escape proof. The own-root proof is a property of
the callable's body: no allocation it owns reaches its own globals or incoming
storage, and its result is a fresh pointer the transfer re-homes. When a caller
stores the returned value in `%State`, the *caller's* root sees the allocation
reach a global and marks an escape barrier; that escape is the caller's and is
handled by `__briev_region_transfer` at the return, so it must not suspend the
producer and strand its transient backing. `Accumulator.own_transfer` records
the own-root transfer regions; `analyze` retains them out of `barriers` after
the union. Undo by dropping `own_transfer`; the union's conservative
classification returns.

Two classification gaps were closed so the proof reaches the builders:

- **Enum variant constructors.** `constructor_key` stripped a `.` qualifier, but
  a variant is spelled `Role::Assistant`; every callable that built an enum
  value was `unsupported`, and `unsupported` propagates up every caller's call
  closure. Both walks now strip `::` as well, modelling a variant construction
  as a fresh aggregate of the current callable.
- **Unresolved type reads.** `binary`, `unary`, `indexed_base` and `cast`
  marked a callable `unsupported` whenever `expression_type` returned `None`.
  `struct`-field reads resolve to no type in the reclamation universe, so every
  `struct`-field comparison, `List` index or cast unclassified its whole
  callable. A resolution gap is not evidence of a user-operator effect: the
  operands are captured conservatively (their storage may be observed) without
  unclassifying the callable. Only a resolved type with user operators still
  unclassifies.

A recursive helper that returns a fresh `String` still cannot be a transfer
region (a return epilogue would block tail-call elimination) and remains a
barrier under another root's escape proof; its intermediate concatenation
storage is bounded by the transcript size in practice.

## Iteration regions (2026-12-05, #223)

A fresh value returned by a callable and dropped by its caller was never
reclaimed when the enclosing loop was a direct self-tail recursion: the
recursion guard refuses a region because its frame `alloca` blocks LLVM
tail-call elimination, so a `Mode::Inherit` caller with no entry region made
every dropped value a plain `malloc` (RSS grew linearly, valgrind reported it
definitely lost).

A **direct self-tail recursion has a proved iteration-boundary consumer** — the
tail-loop lowering already turns the self-call into a parameter-store + loop
backedge. When

- the tail-recursion proof classifies the defn `TailRecursive` (every self-call
  in tail position) and no other callable can reach it back,
- the ordinary region obligations hold: the call closure is classified, it
  allocates, and none of its allocations can be reached from the returned
  value or from incoming storage (self-call arguments are copied into the
  callee's parameters, so an owned value passed to the next iteration refuses
  the candidate),

the defn becomes an **iteration region**: `ReclamationPlan.iteration_regions`
records it (always a subset of `regions`), and the backend

- enables the tail-loop lowering for it (`tail_loop_enabled`),
- emits the frame allocas in the loop's entry block (reused, never growing),
- emits `__briev_region_enter[_closed]` at the head of the loop body and
  `__briev_region_leave` at the backedge, immediately before the parameter
  stores + `br`,
- leaves the ordinary `ret` leave for non-backedge (base-case) returns, so
  every path leaves exactly once.

When the closure contains a barrier or grower the region is also **closed**
(`closed_regions`), which is what lets a parse tree allocated beneath
`coll_alloc`'s suspend be owned and freed per iteration. The backend
intersects `iteration_regions` with the functions it actually loop-lowered
(`LlvmContext::iteration_regions`); a disagreement falls back to the ordinary
region handling, never to a recursive frame. Undo by dropping the frontend
branch and the backend mode; recursive allocating defns return to INHERIT.

Measured on `/tmp/opencode/repro223.bv` (peak RSS, release, `RLIMIT_AS`
1.5 GB):

| case | N=1 000 | N=100 000 | N=1 000 000 |
|---|---:|---:|---:|
| alloc | 1 960 KB | 1 868 KB | 1 784 KB |
| concat | 1 900 KB | 1 936 KB | 1 948 KB |
| json | 1 964 KB | 1 868 KB | 1 868 KB |

Valgrind `--leak-check=full`: ~0 per-iteration bytes lost (the residual
constant ~230 bytes in 10 blocks is `arg()`'s process-lifetime copy of argv on
the module-global variant); outputs match the reference for every case, and
the no-global (entry-region) variant stays correct and valgrind-clean.

## Frame-inheriting allocation fact (2026-12-24, PE-4 W1)

A region frame is emitted only when at least one allocation can adopt into
it. The HIR reclamation query surface now carries a typed
`RegionFrameFacts` keyed by `(owner DefId, allocation NodeId)`; the AST
parity mirror records a deterministic per-owner allocation ordinal, and both
produce the same name-indexed `ReclamationPlan.frame_elided` verdict.

The frame-inheriting set includes the owner's direct allocations, allocations
of transparent non-region/non-barrier callees, inlined concrete member bodies
(no child frame exists at runtime), and allocations returned by a transfer
region (re-homed by `__briev_region_transfer`). It stops at a child region or
a barrier that suspends inheritance. A closed region is the deliberate
exception: its runtime closed-owner record survives ordinary descendant
regions and barriers, so those allocations adopt into the closed owner until
an independently closed child replaces it.

Two consumers use the fact:

- **Iteration eligibility.** A direct self-tail loop is an iteration region
  only when its frame-inheriting set is non-empty. In `arena_bump`,
  `bump_fill` reaches `print_int`/`put_char`, but those helpers own their own
  allocations, so the caller no longer gets a per-iteration frame or tail-loop
  boundary. A loop whose non-region helper returns a raw allocation keeps its
  iteration frame (the forced-failure control).
- **LLVM frame placement.** A proven-empty owner emits no
  `%briev.region.frame`, `__briev_region_enter[_closed]`, or
  `__briev_region_leave`; absent/unknown facts keep the conservative frame.
  The pass is also gated by `frame_elided` for the AST emitter so HIR/AST
  output remains byte-identical.

The fact is evaluated against the final merged plan after escape barriers and
publisher demotion settle. Intrinsic helper-effect edges used for escape
closure are not runtime frame edges; a caller's frame does not own a helper's
internal allocation merely because the liveness table mentions that helper.

## Publisher entry exports + implicit-receiver modeling (2026-12-06, #223)

Two classification-evidence gaps kept the codebender turn path on plain
`malloc` (183 `BARRIER` functions in the emitted IR):

- **Implicit-receiver member defns were unclassified.** `defn set_event(v) {
  event = v; }` mentions the receiver only through bare field identifiers, so
  both walks registered a shadow entry and every `p.set_event(…)` was an
  unresolved method call: capture + `unsupported`, which propagates through
  every caller's closure. Both walks now register a synthetic callable whose
  `params[0]` is the receiver (`self`); a bare field read is a `FieldLoad`
  from it and a bare field store a `FieldStore` on it, so the publication
  analysis sees the call exactly like `p.event = v`. The synthetic still
  shadows a same-named free function.
- **A publisher suspended its whole call subtree.** A callable that stores a
  value into an incoming receiver is a barrier, and `__briev_region_suspend`
  nulls `current`, so every allocation below (including transfer-region
  results dropped at a null parent) had no owner. `ReclamationPlan.
  publish_exports` now maps a publisher to the parameter indices whose values
  it stores into its incoming receiver; the backend emits
  `__briev_region_export(ptr %param)` at the publisher's entry and the
  publisher stops being a barrier. The runtime helper unlinks the value's
  record from every active frame (freeing only the record; the value lives on,
  owned by the receiver). `store ptr %v, ptr @global` in a scoped function
  emits the same export. A computed store (`request = a + b`) or a call site
  whose value reaches nested allocations (a box/list handle whose fields own
  storage) keeps the barrier treatment (`publish_uncovered` +
  `check_export_exactness`): an entry export cannot unlink nested records.
- **Call images do not bar their owners.** The synthesized per-callable
  "image" allocation is a modelling artifact; the escape proof skips image
  nodes, so a producer whose only global-reaching node is its image is
  demoted while any real escaping allocation still bars it.
- **HIR `global()` parity.** The AST walk seeds a module global's memory with
  a self-edge (`external_storage`); the HIR walk did not, which made a grower
  projecting through a global reached via a parameter invisible to the HIR
  escape proof. Both walks now share the seed.

Soundness: a value stored into global/incoming memory is unlinked from every
frame at the store's owner; allocations that survive through an incoming
parameter still refuse the caller's region, so the refusal cascades up the
call chain and no frame frees storage a receiver retains.

Measured (codebender TUI probe, 40 turns, frozen fixture, interleaved,
2 runs): ~190 KB/turn → ~149 KB/turn; barriers 183 → 112. The residual is
`to_string` results that transfer to a null parent because the turn path
stays barred by i64 aggregate-handle stores into `%State`; closing it needs
per-site allocation partitioning (plan:
`docs/plans/2026-12-06-aggregate-return-escape-partition.md`).

### Tail loops across reclamation barriers (#226)

Restoring the region after a recursive call leaves work on the caller's
stack. For a barrier function already proven eligible for explicit tail
loop lowering, suspend once before the loop and restore on return. The
backedge stays inside that scope. A barrier alone never proves tail
position or permits an unsafe loop-carried slot.

### Ownership analysis across roots

Each owner starts with an independent graph. The ordered reducer consumes
results in declaration-key order. Typed HIR groups mutually recursive
callees within each root and interns the resolved components only when
reducing the results. An identically named specialized call in another
root can have different outgoing edges.

The HIR worklist subscribes reads to storage roots as aliases become known.
Writes wake subscribers only on growth. A reader can skip older writes
only while its aliases are unchanged. The AST solver shares the write
operation and its modification epoch. The registered HIR index borrows the
program and source items until overwrite planning finishes, before
release insertion. Roots share immutable callable declarations. A new
specialization detaches that root's declaration table. Each root records
its own resolved call edges and private solver state.

### Overwrite evidence (2026-12-22)

The source filter still identifies adjacent declarations and loops. HIR
emission requires an unambiguous transaction and the same statement pair
at the same position. The HIR walker solves a fresh iteration using the
registered declarations. It records reads, receiver forwarding and opaque
helper inputs. A synthetic store represents the previous payload. Only
a later field store counts as a write. This is a may-write check, not a
guarantee that every path writes. At runtime, `__briev_region_replace`
retires the prior batch only if the published pointer matches a fresh
record exactly. Foreign borrowing permits reading the receiver, so it
cannot establish write-only forwarding without an effect model.
The shared predicate also rejects old
payload reads, escaped roots, unknown effects and other receiver writes.

Debug and `BRIEV_HIR_AUDIT=1` runs compare both plans. AST mode still
constructs its own graph. LLVM checks the source witnesses again before
using a result. Until binding identity survives all rewrites, ambiguous
or shadowed bindings cannot license reuse. Escape results remain local
to the analyzed revision.

## Direct raw pointer results (2026-12-20)

A single explicit mutable raw pointer result returns an address. The LLVM
return conversion can change its register representation without allocating
a result object. Both reclamation walks therefore keep the handle and the
body's actual allocation and alias edges, and omit the synthetic result
image for that case. An address into a caller buffer alone needs no transfer.
A fresh allocation reaching the result still needs one. Wrapped, inferred
and aggregate results retain the conservative image analysis. Revisit this
exception if the raw pointer return ABI starts materializing storage.

## HIR owner analysis (2026-12-21)

Reclamation registers declarations once per program. Each owner starts
with shared tables for bodies, generic definitions, return types, methods,
global types, variant fields and foreign parameters. A specialization
detaches only the tables it writes. This prevents a specialization found
by one root from changing the inputs to another. Nodes, call edges,
constraints, escape facts and solver worklists remain private to each
root. The reducer still consumes results in owner order. No declaration
table survives into a later compilation.

## 2026-12-21 · Reclamation through integer width conversions

A missing conversion route can mean a raw change between the native
signed integer and an exact signed scalar width. Both reclamation walkers
first copy the alias relation. They use the shared width check only after
excluding user operators and looking for a registered route. Require the
same integer protocol and a fieldless, exact-width integer declaration
for each non-base variant. Keep the existing conservative treatment of
unclassified variants. Changing width cannot establish that an address
encoded in an integer has stopped escaping. The returned-address and
unknown-call controls exercise this distinction.

## Allocation and arena analysis (2026-12-22)

The native driver calls `analysis::allocation::analyze_allocations` once
before resource effects and thread placement. A single call graph supplies
both transaction reachability and propagation of arena requirements back
to callers. The allocation walk shares one parameter-escape summary and
one sequence of allocation IDs. Each transaction and definition, including
those inside cells, starts a new dataflow graph and a fresh direct arena
flag. A request for arena storage is recorded before escape analysis can
promote the allocation to the heap. This preserves the conservative runtime
initialization rule.

`analyze_arena_need` remains available to callers that only query arena
requirements. It leaves existing allocation IDs untouched. The checked
HIR release pass derives its own escape facts after later transformations.
A summary from an earlier program revision cannot establish those facts.

### HIR reclamation and registered names

Each independent ownership solve starts with the same callable index.
Registration is append-only during a solve. When at least one root exists,
the ordered reducer seeds the known names once from that index. Each
root then contributes any specializations it introduced. A program with
no roots retains an empty set. Graph nodes, escape decisions and diagnostic
ordering remain local to the same solves as before. Removing or renaming
an indexed callable during a solve would invalidate this optimization.
The AST parity test covers two roots specializing the same generic at
different types and a generic declaration without a root.

## HIR ownership analysis (2026-12-22)

Per-owner graphs share immutable initializer expressions. The component
walk visits built owners and call endpoints. Isolated return images still
contribute allocation facts through the owner index. Classification
visits built owners and handle returns in sorted order. The reducer seeds
registered allocating owners once when at least one root exists, then
merges per-root additions without sharing specialization state.

HIR selects adjacent declaration and foreach pairs in eligible reactive
entry bodies. Eligibility now uses HIR expressions and statement IDs within
the owner. The receiver, loop counter and local declarations must have
distinct names and IDs. A use outside the iteration is checked against
that declaration table. The solver still refuses shadowing. Because LLVM looks up the site by name and position, a
different top-level declaration of that name, a changed contract or a
different projected body prevents authorization. The AST analysis
retains its own site discovery for comparison. This check covers the
entry scope and does not resolve every variable use to a binding ID.

The per-root graph shares registration sets and global indices until
mutation. Points-to sets, memory and call edges remain independent.
The constraint queue allocates load and subscriber sets only for memory
bases and reader sets only for reached roots. A later points-to union
subscribes newly discovered roots to all loads of that base. Queue order
and saturation behavior are unchanged.
