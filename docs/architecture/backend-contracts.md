# Backend Contracts & Decision Record

**2026-08-23** · Distills every architectural decision from the backend
scaffolding effort (plans `2026-08-23-backend-scaffolding-foundation.md`
through `-webstack-v2-completion`, all CLOSED). This is the normative
reference for what each backend IS, how it integrates, and which emission
invariants are load-bearing. **Read this before touching any
`src/backend/<name>/` code.**

Regression prevention rule: if you change something documented here,
update this document in the same commit and say why.

---

## PE-4 frame-inheriting allocation fact (2026-12-24)

The HIR reclamation solver exposes `RegionFrameFacts`, keyed canonically by
`(owner DefId, allocation NodeId)`, plus `ReclamationPlan.frame_elided` as the
AST-parity adapter for emitted LLVM function names. The fact answers one
question per owner: which allocation sites can actually adopt into that
owner's active region frame?

- Direct allocations of the owner are included.
- Calls to ordinary/barrier callees stop inheritance (`Mode::Region` owns its
  frame; `Mode::Barrier` suspends the current frame).
- A non-region, non-barrier callee is transparent and its inheriting
  allocations flow to the caller. A concrete member body that the emitter
  inlines is transparent in the same way even if its standalone callable was
  classified as a region, because no child frame exists at runtime.
- A transfer region's returned allocation is re-homed into the caller frame
  by `__briev_region_transfer`, so that result joins the caller's set.
- A closed owner keeps ownership through ordinary descendant regions and
  barriers until an independently closed child replaces it; a transfer from
  that child is still re-homed to the caller.
- Intrinsic-helper modelling edges (`Callable::calls` for escape closure) are
  deliberately not the frame call graph: a caller does not own a helper
  body's internal allocations merely because the liveness table mentions it.
  `Graph::frame_calls` records actual source/lowering call edges.

The fact is evaluated only after the ordered owner merge and publisher/escape
barrier settlement; recomputing the plan invalidates it automatically (no
name-keyed cache survives a source revision). Iteration-region eligibility
requires a non-empty set in both frontends, so a self-tail loop whose closure
only reaches region-owning helpers falls back to the ordinary recursive
refusal. Remaining empty regions and an empty `main` entry frame appear in
`frame_elided`; `backend/llvm/reclamation.rs` suppresses their frame alloca,
enter, and leave. Missing/unknown facts keep the historical conservative
frame. The HIR sidecar is consumed by the LLVM pass; AST mode uses the same
`frame_elided` verdict to preserve byte-identical emitter parity.

---

## PE-2 effect-summary consumers (2026-12-24)

The LLVM backend consumes the PE-1 `HirFactLayer` through one revision-bound
instance built from the final checked HIR in `AnalysisResults`
(`AnalysisParams.fact_context` carries the target triple). The backend maps a
unique top-level definition spelling to its stable `DefId` once; all fact
lookups, census tokens and invalidation keys are `DefId`/`NodeId` based.
Names never key a fact.

### Read-only function attributes

LLVM attribute group **#16** is the dedicated `memory(argmem: read)` group
(`mustprogress nofree norecurse nosync nounwind willreturn`). A definition
selects #16 only when all existing guards are clear (not may-trap, not
raw-memory, not `exit_prog`) and its settled `EffectSummary` proves:

- no writes, no observable effects and no unknown effect sites;
- no `may_escape`;
- every recorded read is through a parameter (`MemoryAccess::Param`) — no
  global or unknown read.

Otherwise the pre-existing #8 (argmem readwrite) remains. A summary whose
status is `Unknown`/`Defeated`, or a definition with no unique top-level
`DefId`, never consumes the fact and stays on #8/#13/#15. Attribute selection
records `llvm.memory_attr.argmem_read` in the proof census with the canonical
`FactId`; rejected proven summaries record a `missing_fact` reason such as
`write-effect`, `read-outside-arguments`, `observable-effect`,
`unknown-effect@N` or `may-escape`.

`EffectSummary` includes contract expressions (pre, post, watchdog) because
they are emitted code, and `vol`-modified statements / atomic field accesses
are explicitly defected. HIR `StructDef` lowering now preserves the parser's
`atomic_fields` metadata so this test is structural, not a type-name match.

### Summary-guided scalar state-load reuse

`FunctionContext.state_value_cache` holds scalar state-field loads across
statements. It is consumer evidence, not an alias oracle:

- an intra-function state store removes that one field (all other stores
  clear the map);
- after a direct call, `llvm.state_load.effects` reads the callee's settled
  summary and removes only the fields named by its `Global` reads/writes;
- aggregates, pointer fields and atomic/volatile fields are never cached;
- an unknown/unproven summary, any `may_escape`, unknown effect site, or a
  `Param` access on an addressable parameter clears the whole map;
- every control-flow/loop boundary, branch arm and merge clears the map; a
  call through an intrinsic, foreign boundary, closure, indirect target or
  inlined body clears it regardless of summary.

The optimization is therefore limited to a proven direct-call boundary in
one basic block/straight-line path. It preserves FP order and does not
introduce any new language keyword or user-visible syntax.

---

## PE-4 explicit-free adoption-record consumer (2026-12-24)

The frontend computes `AllocationLifetimePlan` once from the final HIR
(`src/hir/allocation_lifetime.rs`) and carries it on `AnalysisResults`. The
fact is keyed by the allocation expression's stable HIR `NodeId`, never by a
function, type, or benchmark name.

A site is admitted only when every modeled returning path either explicitly
reclaims the allocation (`Free#`, an owned-release sink, or a callee parameter
whose summary proves reclamation) or proves the pointer null, and no path
publishes it through an escaping store or opaque call. Interprocedural
parameter summaries reach a greatest fixed point; raw-pointer field coverage
is tracked as direct/recursive field chains with cycle guards, so a linked
structure is admitted only when the traversal genuinely reclaims every node.
Conditional or missing frees, escaping stores, aggregate construction, lambdas,
unknown calls, and unresolved syntax fail closed.

### LLVM handoff and lowering

HIR call emission carries an explicit `IntrinsicSite { analysis_id,
allocation }` down the intrinsic call arguments; allocation sites are never
inferred from ambient state. For a planned `Malloc#`/`Alloc#` expression the
emitter appends the internal comment `; briev.alloc_site=<NodeId>` to the exact
`@malloc` instruction. The reclamation pass consumes that marker and:

- leaves the marked `@malloc` untracked (no `__briev_region_malloc` and no
  16-byte adoption record);
- still lowers the source `Free#` to `__briev_region_free`, which walks active
  frames and falls through to `free` when no record exists; and
- strips the marker from emitted IR.

Every unproven or unmarked allocation keeps the existing
`__briev_region_malloc`/adoption path. The consumer is deliberately
fail-closed: an inconclusive HIR construct, an ambiguous callee name, or a
summary that does not converge yields an empty plan.

Evidence: `tests/allocation_lifetime.rs` covers unconditional free (untracked),
conditional skip (tracked), escaping publication (tracked), and the
`linked_list` shape (one `malloc` in `build_nodes`; explicit
`__briev_region_free` retained in `release_nodes`). Backend unit tests cover
the marker present/absent handoff and marker stripping.

---

## Reactive exports and SSA function boundaries (2026-12-21)

The executable's ABI symbol `@main` does not give a Briev node special
entry semantics. Webstack consumers can call the live wrapper `txn_main`
just as they can call `txn_entry`. An inlined dispatch body alone cannot
prove that a wrapper is unused. Each direct SSA emission starts with fresh
function-local bindings and register facts, including adaptive dispatch.
This keeps collection handles private to the body that created them.
Eliminating a wrapper requires evidence about every caller and export.

## 1. Per-backend charters

| Target | Extension | Charter |
|--------|-----------|---------|
| **LLVM** | `.bv` `.ebv` | Reference implementation. Native binaries, embedded mode (`halt#`→`wfi`), wasm32 for webstack. Full language surface. |
| **VM** *(emit mode)* | none — `--backend vm` | Finish compilation on ANY machine with a tamer: one `.bounty` archive ships everywhere; macros adapt at install time. Output is `.lair` bytecode consumed by the self-hosted tamer (`lib/tamer/`) driven by `tamer/install_sim.c`. |
| **SPIR-V** | `.abv` | Standalone GPU kernels: valid Vulkan/OpenCL compute binaries validated by spirv-val. Kernel selection/bodies come from the frontend accel analysis. NOT related to `--accel` offload (that is `BackendKind::Gpu` through LLVM). |
| **CIRCT** | `.sbv` | Synthesizable register-level hardware: MLIR (HW+Comb+Seq) that real CIRCT accepts, Verilog-exportable, simulable, synthesizable. |
| **Webstack** | `.rbv` | Rendered Briev → wasm32 via `LlvmBackend` + `GlueWebGenerator` JS shim (`src/glue/web_generator.rs`). v2 only — the TS emitter is deleted. |

Routing truth lives in `config/targets.dbvl`; dispatch in `src/compile.rs`
`codegen()`. The VM has no file extension BY DESIGN — it is an emit mode
of the same language, reachable via `--backend vm` or `brievc bounty`.

---

## 2. Uniform integration contract

1. **Analysis once.** `analyze_program` runs in the pipeline
   (`compile.rs codegen()`), never inside a backend. Every backend
   consumes the same `AnalysisResults` (dependency graph, accel entries,
   …). Backends CONSUME frontend decisions; they do not re-derive them.
2. **Capability matrix required.** Any backend without the full surface
   declares `CAPABILITIES` (see `src/backend/capabilities.rs`) and the
   pipeline runs `validate_program` BEFORE codegen. Out-of-surface
   constructs are compile errors with what/why/fix — never runtime traps,
   never silent drops.
   - ⚠️ LLVM claims full surface and skips the gate. That claim must stay
     true: the Statement::Match regression proved an unguarded "full"
     claim hides holes. If LLVM gains a gap, either fix it or shrink the
     declaration honestly.
3. **Errors channel pattern.** Constructs discovered unsupported DURING
   emission go into a backend error accumulator
   (`VmBackend.errors`, `CirctBackend.errors` RefCell); the pipeline
   hard-errors non-empty after generate. Pattern: record_unsupported()
   with dedup.
4. **Determinism law.** ANY HashMap iteration whose order feeds emitted
   output OR program rewriting must be sorted by key (or use BTreeMap).
   Violations produced different binaries per process (BUGS.md
   "rbv nondeterminism", CIRCT cell modules).

---

## 3. Cross-cutting emission laws

Hard-won in this effort; each one corresponds to a real defect class.

| Law | Failure it prevents |
|-----|---------------------|
| Result ids exist only when a result type exists | Phantom operands on result-less ops (OpUnreachable wc=2) |
| Terminators via TYPED builder methods only | Raw inserts leave selected_block open → NestedBlock panic |
| Decorations carry EXPLICIT operand lists | dr::Builder::decorate silently dropped params on the wire |
| SPIR-V globals section ordered: annotations → types/constants → variables | §2.4 layout violations ("invalid layout section") |
| Function-scope OpVariables are the FIRST instructions of entry block | "All OpVariable instructions…first block" |
| LoopMerge targets: BOTH merge and continue blocks always exist; continue carries the unconditional back-edge | Undefined forward refs / zero-back-edge loops |
| Guards: PRESET the slot, then ONE conditional set. Never two sequential whens where the second reads the mutated slot | EQ returned 0 for equal values (tamer), Abs-style logic corruption |
| Struct-of-array element reads LOAD; address-handles only for genuine structs | Pointers pushed onto value stacks |
| Contract placeholder wires forbidden — the condition op IS the definition | Duplicate result definitions |
| LLVM IR float literals always carry a decimal point (`{:?}`, never `{:e}`) | `1e-4` parses as an integer token — clang/opt reject the module |
| `%briev.field` constant order = C `BrievField` order (name, kind, host, elem, count, is_write, proj) | proj_offset at the wrong index misaligns runtime reads; opt type error |

> **2026-11-20 (`fun.terminated` ownership).** `FunctionContext.terminated`
> is a *statement-level* flag: it says whether the buffer currently open has
> already been given a terminator. Any construct that emits a JOIN block after
> divergent branches must treat it as a value it borrowed, not one it owns —
> save it on entry, restore it before emitting the join. `emit_match` did not,
> so a value `match` whose LAST arm diverged left `true` behind; the enclosing
> body loop read that as "the block is finished" and broke, emitting the merge
> block with a `phi`, no terminator, and no continuation (issue #148,
> BUGS.md 2026-11-20). The all-diverging case is the exception that proves the
> rule: there IS no live continuation, so it sets `true` deliberately.
> Regression: `tests/diverging_arm_match.rs` (arm-position matrix).
>
> **2026-09-24 (stateless-defn × arena).** Stateless-body emission laws
> (stateless-defn ABI, plan 2026-09-23-frgn-elimination-round-2.md):
>
> | Law | Failure it prevents |
> |-----|---------------------|
> | A defn or callable `txn` emitted WITHOUT `%state` (needs_state fixpoint = false) never references `%State` — `emit_arena_alloc` falls back to `@malloc` while `fun.stateless_body` is set (set/cleared by `emit_definition` and `emit_callable_txn`) | clang "use of undefined value '%state'" — arena lowering (string concat, Alloc#) inside `define @f(i64 …)` (arena_churn/digits_of_int) |
> | Alloc# strategy gates that choose Arena (`arena_ptr_idx`, analysis strategy, explicit `Arena`) require `!stateless_body`; stateless falls back to malloc/alloca and bookkeeps **Malloc** | Arena bookkeeping on a malloc'd pointer → Free# skips `@free` → leak |
> | The arena-fields-in-%State decision (`needs_arena`/`arena_ptr_idx`) is program-wide; the stateless-vs-stateful decision is per-body — emission must honor BOTH, never infer one from the other. `compute_export_needs_state_with_arena` feeds the same arena set to export ABI and body emission. | The AST fixpoint runs before arena lowering exists; inferring "arena fields ⇒ has %state" reintroduces %state into stateless signatures, while omitting arena leaves a stateless wrapper calling a stateful callee |
>
> **2026-09-24 (name shadowing).** Name-resolution law: a LOCAL binding
> (defn/txn param or `let` register — `fun.let_bindings`) SHADOWS a
> top-level pooled instance or field of the same name at EVERY resolution
> site. `instance_prefix_for` resolves local-first; call-argument
> `box_pooled` and the foreach-iterable guard skip the global path when
> `get_local(name)` is present. Only the generic identifier arm was
> local-first before; the three global-first sites boxed the pooled
> columns into a stateless body (clang `%state` error) and passed the
> global instance where the source passed a local param
> (hash_ops_idio/float_fmt — BUGS.md 2026-09-24).
>
> **2026-09-24 (block-tracking truth).** `FunctionContext.cur_block` MUST
> always name the block the append-only output buffer is actually open on.
> Inlined member bodies leave their final `match_end`/`foreach.end` region
> open (unterminated, for the caller's continuation) — restoring the
> pre-call block after `emit_member_body` makes every loop-boundary phi cite
> a block that never branched: countdown `init_pred` (`%entry` vs
> `.match_end_N`) and latch `body_final` (`.cdb_` vs `foreach.endN`) → clang
> "PHI node entries do not match predecessors". Rule: NO cur_block
> save/restore across inlined bodies; the 2026-09-08 cursor-foreach leak
> class is covered by the `let_binding_allocas` + `foreach_break_labels`
> restores (keep those). Cross-function: `cur_block = None` at every
> function start. Undo path: any reintroduced restore needs a failing IR
> test naming the bad predecessor (BUGS.md 2026-09-24).
>
> **2026-09-24 (statement-match routing).** Every hand-rolled statement
> walk (loop engine `emit_countable_body`, `emit_guard_body_stmt`,
> `emit_guard_block`, and any new walker) MUST route statement-position
> match — both `Expr::Match` inside `Statement::Expression` and direct
> `Statement::Match` (composite-produced, `plugin/composite.rs`) — to
> `emit_statement` (the `.smt_*` statement path; `emit_stmt.rs` 2026-09-14
> conversion). A generic `emit_expr` fallback probes valueless arms as
> Void and emits invalid `phi void`; a `_ => {}` catch-all silently drops
> the match (the 2026-08-23 callable-txn class). `term`/`endprogram`/
> let-value positions stay on `emit_expr` — they are VALUE positions.
> `emit_match` additionally never emits `phi void` (Void merge = label
> only; the typechecker rejects reading the Void result). Failure:
> clang "void type only allowed for function results" (enemy_swarm,
> BUGS.md 2026-09-24). Undo path: failing tests
> `test_statement_match_valueless_arms_emits_no_void_phi` +
> `test_void_match_value_emits_no_phi`.
>
> **2026-09-06 (plan 2026-09-06-cpp-expressiveness.md).** New emission laws
> for the C++-expressiveness surface:
>
> | Law | Failure it prevents |
> |-----|---------------------|
> | Pointer intrinsics (`PtrAdd#`/`PtrSub#`/`PtrDiff#`/`PtrEq#`/`PtrLt#`) treat bases as BOXED i64 handles — unconditionally `inttoptr` in, `ptrtoint` out; `&` boxes and `as Ptr<T>` retypes without changing the SSA value | `getelementptr` on an i64 SSA value — clang rejects "defined with type 'i64' but expected 'ptr'" |
> | `PtrAdd#`/`PtrSub#` always emit `getelementptr inbounds` | Silent OOB arithmetic escaping the inbounds UB contract |
> | Atomic orderings flow from the field carrier (`field:ordering`) and intrinsic ordering args (`ordering_arg()`); default `seq_cst` | Silent ordering downgrade or invalid IR (`fadd fast` on i64) |
| Atomic lowering is target-strongest, never silently downgraded: LLVM native orders; PTX `seq` = `fence.sc.sys` + acquire/sys atomic; Vulkan `seq` = `AcquireRelease\|UniformMemory` + `OpMemoryBarrier` (a target bound, not cross-device C++ `seq_cst`); CAS failure semantics never carry Release/AcquireRelease on Vulkan | Invalid SPIR-V (`Unequal Memory Semantics must not use Release`) or a false sequential-consistency claim |
| `AtomicLoadN#`/`AtomicStoreN#` widths are literal 1/2/4/8 bytes; a width cannot fall through to an 8-byte access | Silent wrong-width atomic memory access |
> | SIMD intrinsics gate pointees at the TYPECHECKER (`Ptr<scalar>` = universe entry with no fields); element shape derives from storage size + float bits at the emitter | Element-wise arithmetic on struct pointees; unwarpable LLVM types |
> | SIMD chunk emission: loads → compute → store within one chunk (overlap-safe) | Aliased dst corrupting reads within a chunk |
> | Runtime-count SIMD loops use alloca induction variables, never phis from an unlabeled current block | Phi predecessors referencing the caller's unnamed block — invalid IR |
>
> **2026-09-06 (ISR plan, docs/plans/2026-09-06-isr-handlers-and-sections.md).** ISR emission laws:
>
> | Law | Failure it prevents |
> |-----|---------------------|
> | The mechanism resolves explicit-`<>` → profile (`ctx.isr_mechanism`) → error naming both fixes; validated against config/isr-targets.dbvl at the TYPECHECK | The asm<target> dead-data gap — unvalidated target strings reaching codegen |
> | The calling convention comes from the mechanism row (`IsrConv`), never name-matched in the backend | Convention drift between config and emitter |
> | Vector table entries are plain `ptrtoint (ptr @h to iN)` constexprs; the linker applies the Thumb bit via symbol relocation | LLVM 18 rejects `or` constexprs in globals; faking the bit in IR fights the linker |
> | The default handler's spin loop branches INTO the spin label from entry | Entry block with a self-predecessor — "Entry block to function must not have predecessors" |
> | When a program declares ISRs, state is the GLOBAL `@__briev_state`; every `%state = alloca` site aliases it via emit_state_base (zero-GEP) | ISR bodies (hardware stack) reading main's frame alloca — undefined `@field` loads |
> | ISR bodies + contracts are liveness roots in compute_referenced_fields | ISR-only counters eliminated as dead → undefined `@field` references |
> | `-> Void` definitions emit `ret void` | `ret void 0` — clang rejects |
>
> **2026-09-06 (Phase 8, section placement).** `section(".name")` on defn/const
> emits the LLVM section attribute (`section "..."` on the define / on the
> `@constant` global); the transitive no-alloc proof (check_section_proofs)
> runs at the TYPECHECK — the backend consumes the placement without re-proving
> it (frontend-driven dispatch).
>
> **2026-09-25 (accel descriptor + probe sandbox, BUGS.md 2026-09-25).**
> Three laws from the baseline-sweep accel bugs:
>
> | Law | Failure it prevents |
> |-----|---------------------|
> | The emitted `%briev.kernel` descriptor table (kernel.rs) is the LLVM mirror of the shared `BrievKernelDesc` ABI (`lib/runtime/briev_accel_rt.h` + `src/accel_rt.rs`) — any member added to the ABI is added to the table in the SAME commit, with the entry tail explicitly zeroed per the documented zero contract (`n_images 0`, `ptx null/0`, `program_bytes 0`, `seed_fields null/0`, `block_per_workitem 0`). Pinned from both sides: `test_kernel_desc_abi_layout` (member list + `size_of`/`offset_of`) and `accel_rt::desc_abi::test_briev_kernel_desc_abi_pinned` | Reader reads `ptx`/`ptx_size` past a 5-member entry → garbage memcpy size → SIGSEGV (nbody_newton_accel, 2026-09-25) |
> | Anything that runs txn bodies OUTSIDE the reactor (probe lanes, self-test, future replay tools) must leave NO global trace: `briev_accel_run_probe_<name>` snapshots `@briev_begin_<name>` before the lanes run and restores it after the verdict commit (bodies with a beginprogram precondition carry the goal check, which clears the REAL flag when the goal is met on the probe's state COPY) | Probe clears the entry flag → the real reactor's node never fires again → busy hang (nbody_newton_accel, 2026-09-25) |
> | Module-level derived constants (`state_size_bytes`, `state_ptr_param`) are computed AFTER every pass that grows their inputs (`build_field_index`, synthetic field registration, `apply_field_modes`) — never at the top of `generate()` | Frozen empty-world answer: probe received `state_size 0` for every program → 1-byte lane buffers → OOB gate → coin-flip verdicts, nondeterministic `0` output |


---

## 4. VM / tamer specification

### 4.1 `.lair` format (writer: `vm/assembler.rs`; reader: `tamer/install_sim.c`, `lib/tamer/loader.bv`)

```
header: "LAIR"(4) ver(u32)@4 endian(u8)+rsvd@8 flags(u32)@12
        then u64 section offsets/sizes @16..80:
        str_off str_size fn_off fn_size bc_off bc_len host_off host_size
strings: NUL-separated name table
fn entry: 20 B = name_idx(u32) bc_offset(u64, SECTION-relative)
          + bc_len(u32) local_count(u16) arg_count(u16)
host entry: 12 B = name_idx(u32) id(u32) arity(u32)
bytecode: opcode stream (opcodes in src/backend/vm/assembler.rs)
header total: 96 bytes
```

- **Addressing is BASE-ABSOLUTE**: readers index from the lair pointer;
  fn-table `bc_offset`s are section-relative and converted by the
  producer (manifest `entry_bc` ships ABSOLUTE).
- Multi-byte readers stitch BYTES via read_u8 (unaligned-safe).
- Host-table lookup lives in C (`briev_rt.c briev_host_arity_of`) — the
  Briev-side struct walk across the defn boundary was unreliable.

### 4.2 Canonical host-service ids

`Print#=0, Log#=1` (src/backend/vm/mod.rs). Unknown services ≥1000,
first-use order among themselves, rejected loudly at run time
(`briev_host_fail`). Names ride in the string table for diagnostics only.
Arity is recorded per call site into the 12-byte host entry — the
interpreter pops exactly that many slots.

### 4.3 Export ABI (Briev → native)

EVERY exported defn takes a LEADING `%state` pointer. C drivers calling
exports MUST declare it; omitting shifts every argument by one register
and produces phantom behavior. State writes from defn bodies do NOT
round-trip through the %state view — C owns memory/tables; Briev exports
pure functions (the `step()` pattern).

### 4.4 Bounty archive

Magic `BOUNDATA\0`(9) + ver/flags/count (u32 ×3 = 21 B header);
per-section `type(1)+offset(u64)+size(u64)` = 17 B entries; data at
absolute file offsets. Manifest JSON includes `entry_bc` (absolute byte
offset of the user entry function — user fns emit AFTER prelude helpers).

### 4.5 Conformance metric

`tools/parity_harness.sh` + `parity_expected_values_match_independent_evaluation`.
Corpus: `tmp_fixtures/parity/*.bv` (OWNED by this plan — sweeps must not
delete). One fixture per opcode family as opcodes grow. EXPECT lines are
locked against an independent evaluator, so host semantics == baked
contract == tamer behavior.

---

## 5. SPIR-V specification

- **Typed dr::Builder emission ONLY.** Raw insert_types_global_values of
  types/decorations/constants caused a seven-defect stack (duplicate ids,
  dropped decorate params, misordered layout). TypeCache replaced by a
  Briev-type dedup map over typed helpers; single id space.
- **build() buckets the globals section**: decorations → types/constants →
  variables (SPIR-V §2.4 puts annotations in their own section).
- `instr()` allocates a result id ONLY when a result type exists.
- LoopMerge names merge AND continue; both blocks always emitted; the
  continue block carries the unconditional back-edge (exactly one).
- Function-scope OpVariables pre-declared in ENTRY (locals pre-scanned via
  `collect_locals`); values stored later.
- Kernel selection/bodies from `AnalysisResults.accel`: eligible
  AccelEntries only; body = `shape.kernel_stmts` (PROVEN statements);
  `shape.index_var` binds to GetGlobalId(0). A GLCompute invocation IS one
  work item — no induction loop.
- Entry-point interface lists every Input variable + the SSBO variable.
- State = ONE Block-decorated StorageBuffer: fields sorted by name,
  explicit MemberOffset layout, ArrayStride on arrays, descriptor set 0
  binding 0. Reads/writes via AccessChain (+Load/Store).
- **CPU lane counted batch** (2026-12-24, PE-3): when the canonical loop
  descriptor for `@txn_<name>` is `Proven`, increasing, parity-equal to the
  legacy `LoopShape`, and has a resolvable bound, the CPU lane resets the
  work-item counter to zero, iterates while the counter is below the bound,
  calls `@txn_<name>_cpu` per work item, clamps the counter to the bound on
  completion (a non-progressing body exits without clamping), and invalidates
  the resident working set once after the loop. The counter
  is loaded/stored in its native field width (sext/zext or trunc at the
  i64 comparison boundary), and the loop carries no fast-math/reassociation
  flag. A
  `Defeated`, `Unknown`, parity-mismatched, or non-increasing descriptor
  keeps the historical one-call CPU lane. The GPU lane and its single
  dispatch are unchanged; CPU and GPU claims name their lane.
- **`.bv` dispatch wrapper gate** (2026-09-02,
  `--accel-cpu-fallback N`): the `@txn_<name>` wrapper's GPU lane checks
  the WORK-ITEM count (not workgroup count — the wrapper runs before the
  blob's LocalSize is known; work items are the runtime's dispatch
  argument) against the threshold. Const-bound shapes fold at compile
  time (`br` straight to the CPU lane); runtime-bound shapes emit
  `icmp uge` + branch. `.abv` is GPU-only by charter — the flag never
  touches it. Probe functions are not threshold-gated in v1 (the probe
  measures both lanes and commits a verdict regardless).
- **Load#/Store# take ADDRESS EXPRESSIONS** (2026-08-26, plan §2.3):
  `Load#(field)`, `Load#(field[i])`, `Store#(field[i], v)` lower to
  SSBO AccessChain + OpLoad/OpStore; scalar state fields join the
  collected buffer surface. Numeric addresses do not exist in Vulkan
  address space — a non-address argument is a capability error naming
  the valid forms, and a byte-width argument must match the declared
  element size.
- **Scalar types are universe-driven** (2026-08-26, plan §2.4): the
  casting graph's SPIR-V table resolves (protocol, metadata) → shape.
  Briev `Int` emits `OpTypeInt(width, signedness=1)`, `UInt` signedness=0;
  Bool is OpTypeBool (not an i8). Int widths 8–64, Float widths 32/64;
  heap categories (String/Blob/Char/Data) and out-of-range widths are
  capability errors naming the category and fix. No type-name matches in
  the emitter.
- **Typed access**: one-argument `Load#(Ptr<T>) -> T` is a typed load
  (width/alignment from the declared pointee via the casting graph), and
  `VolatileLoad#(Ptr<T>) -> T` / `VolatileStore#(Ptr<T>, T) -> Bool`
  (2026-08-27) add the volatile form through the boxed-pointer ABI. Raw `Int`
  addresses and explicit-width `Load#(addr, width)` calls keep the unsigned
  integer byte-load semantics returning `Int`; `Store#` remains raw.
- **Foreign imports** (2026-08-27, plan 2026-08-27-cbv-foreign-hardware-
  and-mmio.md Slice A): `extern Name(ports) -> outs from "path";` emits an
  `hw.module.extern` blackbox whose port list uses the ONE-paren-list
  grammar (inputs `%`-named, outputs BARE-named — no `-> (outs)` wrapper;
  that form belongs to `hw.instance`). Implicit `clock`/`reset` injection
  matches defined cells so instance sites are shape-identical. Referenced
  HDL copies beside the output (missing file = hard error). Extern cells
  contribute NO program-visible variables.
- **MMIO pins** (Slice B): numeric `@`-addressed triggers are top-module
  INPUT ports emitted ADDRESS-SORTED from the live `mmio_vars` table
  (deterministic layout rule). Dynamic/symbolic trigger addresses are
  capability errors (hardware pins are static). Pin assignment is a
  typechecker-level input-pin error.
- **Device-local residency ABI** (2026-08-31, plan 2026-08-31-gpu-next):
  the runtime driver keeps TWO buffers per kernel — a DEVICE_LOCAL working
  set the shader actually reads/writes (bound in the descriptor set), and a
  HOST_VISIBLE|HOST_COHERENT staging window the runtime writes. Seed and
  scalar counters cross inside the dispatch submission (vkCmdCopyBuffer with
  transfer→compute barriers); results stay in VRAM until
  `briev_accel_download` pulls them (`download_dev` op). An all-host
  fallback (no VRAM type / no 2D op) preserves the pre-residency behavior.
  Rationale, measured: a mapped-host SSBO makes every array read cross PCIe
  (~4GB/s effective — GEMV 15.5ms); VRAM residency cut it to 0.9ms
  (~38 GFLOP/s). "Device residency" means VRAM, not mapped host memory.
- **Driver traps (recorded, do not regress)**: a VkBufferMemoryBarrier with
  buffer = NULL is INVALID — the driver silently drops the entire command
  buffer (symptom: outputs stay zero, submit "succeeds"). The runner's
  runtime files are COPIED next to the generated runner: recompiling a
  runner after editing lib/runtime without recopying runs stale code.
- **Dispatch geometry** (§2b of gpu-next): the kernel may reconstruct its
  linear index as `i = gid.y * cols + gid.x` when the analysis derives
  `work_cols` from the body's own shift/mask decomposition. Correct under
  ANY launcher covering the total count (flat 1D gives gid.y == 0). The
  bounds guard is REQUIRED for 2D shapes (tail reaches cols-1 items) and
  for literal counts not divisible by the workgroup size.
- Canonical host ids mirror the VM table (`GetGlobalId#` etc. lower to
  BuiltIn inputs here).
- Validation: spirv-val on every emitted binary + spirv-dis structural
  sweep (GLCompute entry point, LocalSize mode, Block decoration,
  StorageBuffer class, DescriptorSet 0 / Binding 0) via the shared
  `validate_and_disassemble` helper (`test_harness_structural_sweep_on_scale_kernel`).
  Vulkan-runner smoke test is probe-gated (skips loudly without a runner).

---

## 6. CIRCT specification

- **Ports:** clock is `!seq.clock` (never i1); triggers/state render via
  mlir_type.
- **Sequential semantics (wire-map v2, 2026-08-25 — registers FIRST):**
  hw.module bodies are MLIR graph regions; circt-opt accepts
  use-before-def (probed). Phase A — init constant + `seq.firreg` per
  output var, each register consuming a forward-named `<var>_next` wire;
  the wire-map points at REGISTER OUTPUTS from the start. Phase B — txn
  bodies emit against live register outputs; assignments compute new
  wires and repoint pending (reads see cycle-start state = NBA
  semantics); guarded bodies mux on condition. Phase C — defines the
  forward-referenced `<var>_next = mux(%reset, init, pending-or-reg)`
  wires. Reset forces init; unwritten vars hold.
  The previous scheme (bodies read init constants) folded guards to
  compile-time constants and fired transitions unconditionally — a
  guarded counter ran past its bound, diverging from the interpreter at
  the bound cycle. See BUGS.md (2026-08-25).
- **Contract obligations as ports (2026-08-25):** pre-guard evaluated on
  live state GATES the commit: `commit = mux(pre_ok, computed_next,
  current_reg)` — refusal holds state and raises `halt` (registered OR
  of refusals). Post-guard is evaluated on COMMITTED next values via a
  shadow wire-map, as an implication `¬pre ∨ post` (a refused txn
  carries no post obligation), ANDed into the `check` output port.
  Toolchain findings driving this form: pinned build has NO `seq.assert`;
  module-level `sv.assert` is rejected ("non-procedural region");
  procedural `sv.assert` inside `sv.alwaysff (posedge %i1)` works but
  would need an extra i1 event input — ports need none and are
  simulatable everywhere. An inconsistent contract pair (post falsified
  by an accepted commit) shows up as a check drop in simulation — that
  is the violation signal, and sim parity caught exactly this on the
  counter fixture's original `[c<255][c<255]` pair.
- **seq.firmem memory macros + loud-default policy (2026-08-25,
  seq-firmem plan):** state arrays past `circt.firmem_min_depth`
  (config, 64) with zero init, single writer, and no postcondition
  element references default to the macro; everything else register
  file. `mem let` / `reg let` pin per-variable (pins are validated —
  impossible pins are capability errors naming the fix). Default-policy
  decisions surface in ONE aggregated note naming each array + reason;
  explicit pins silence it. Latency-0 reads keep cycle-exact parity
  with the interpreter; the §3.4 commit gate rides the write enable.
  Export: SeqToSV lowers firmem to an externally-generated module —
  brievc emits reference-implementation companions (`<var>_<D>x<W>.sv`)
  linked by the harness (BUGS.md: circt-opt cannot emit these bodies).
  Vivado A/B on xck26: 17 FF + 10 LUTRAM (macro) vs 522 FF + 242 LUT
  (registers).
- **Multi-txn arbitration:** several txns writing one var resolve by
  program order (last commit gate wins). Single-txn-per-var is the
  tested surface; beyond it stays honest via this documented rule.
- **Type lowering:** universe-driven (rule 19) — width from rt.bytes,
  signedness from protocol category (`Cast.Int`→siN, `Cast.UInt`→uN,
  `Cast.Float`→fN); BitRange widths honored. REQUIRES the normalizer
  keep-set to preserve `Cast.*` properties (they were being stripped —
  that was the "everything renders i64" bug). Top-level `let` IS state
  and must reach var_types.
- **Honest comb subset ONLY:** add/sub/mul/divu/divs/modu/mods/shl/shru/
  and/or/xor/parity/mux/icmp/neg/hw.constant. comb has NO ctpop/ctlz/
  cttz/rev/sqrt/sin/cos/pow/floor/ceil — those arms emitted unparsable
  MLIR and are deleted; unknown intrinsics record capability errors.
  Abs# lowers honestly (neg+icmp+mux).
- **No silent drops:** every unsupported construct records into
  `errors` (RefCell) → pipeline hard-error. cell_defs iterated SORTED.
- **Contracts:** see "Contract obligations as ports" above — pre gates
  the commit (refusal ⇒ hold + halt), post is an implication on
  committed values into `check`.
- `UInt[N]` source syntax is an ELEMENT ARRAY (Vector), not a sized
  scalar; Constrained/BitRange types are currently programmatic-only
  (parser gap, logged).
- Validation (2026-08-25, all tiers LIVE): probe-gated `circt-opt`
  round-trip (`test_emitted_module_parses_under_circt_opt`,
  `circt_tools_available()`); full chain in `tools/hw_harness.sh`
  (parse → lower-seq-to-sv + export-verilog → verilator lint →
  SIMULATION PARITY — 270-cycle verilator --binary run diffed against
  locked `.expect` sequences derived from interpreter semantics,
  generators in `tmp_fixtures/hw/*.expect.gen.py` → optional Vivado);
  synthesis via `tools/vivado_check.sh` on KV260 xck26-sfvc784-2LV-c —
  generated counter FSM synthesizes to 21 LUTs
  (`VIVADO_SYNTH=1 VIVADO_REPORT_DIR=... tools/hw_harness.sh`). HW corpus:
  counter, adder, array (register file), watchdog (countdown monitor).

---

## 7. Webstack specification

v2 only: `LlvmBackend` (wasm32-wasi target) emits the module;
`GlueWebGenerator` emits the JS shim; flush batching implemented in
`emit_stmt.rs` (`__web_flush_buf` / count-parameterized
`__web_flush_state` at term boundaries). AddressOf# is implemented in
LLVM intrinsics (eprintln diagnostics remain an opportunistic sweep).
There is no TS emitter.

---

## 8. Known limitations (open, deliberate)

1. **Convergent-txn loop engine** — a convergent txn whose guard never
   changes across iterations may spin (param-slot stores not persisting
   was observed pre-refactor; superseded architecture means it is
   UNVERIFIED today). Re-run the lib/tamer/vm.bv vm_loop repro before
   trusting either verdict. Related: Version-DAG phi fix (CLOSED).
2. **Sized-scalar source syntax** — BitRange types unreachable from the
   parser (programmatic-only). Spec decision needed.
3. **Vulkan smoke test** — needs an installed runner.
4. **LLVM diagnostics sweep** — eprintln warnings (AddressOf#, main.rs
   unused) remain an opportunistic house-style pass.

## 2026-11-05 — conditional socket borrowing

Controlled socket clients retained temporary wrapper allocations because the
memory-effect table did not classify the synchronous socket ABI. Platform
configuration now declares copying calls and a conditional sendto rule:
MSG_ZEROCOPY must be absent from every possible flags value. Unknown, missing,
zero-copy and mixed flags remain capturing. A bounded bitwise constant lattice
preserves pointer provenance and becomes unknown on saturation. The kernel
contract is documented at https://docs.kernel.org/networking/msg_zerocopy.html.
Regression tests cover copying, retained and dynamic sends, provenance and
saturation; controlled native peers check memory and descriptor cleanup.

The connect fixture also exposed unclassified concrete method calls in address
construction. Register explicit-receiver methods in the call graph and dispatch
those calls using the receiver type. Preserve member shadowing even for methods
whose effects cannot be modeled; implicit receiver fields, generic members,
chain back-references and dynamic dispatch remain conservative. Tests retain
returned pointer aliases and reject a same-named free-function fallback.
### Structured-value reclamation barriers — 2026-11-05

Region analysis registers available source definitions independently of direct-call liveness: implicit casting edges may reach them. Destructured payload types retain generic substitutions. Slices conservatively carry both fresh storage and backing aliases. Indexed casts use type-checker inference; pure intrinsic methods use the declared effect registry.

Plain bindings copy their initializer's provenance; only destructuring loads
elements. Literal numeric constants carry value facts without aliasing global
storage. Unknown and custom-operation indexing still captures its inputs and
blocks reclamation until the operation's effects can be proved. Registering
available bodies is conservative but can increase analysis cost on large inputs.
### Field receivers evaluated twice — 2026-11-05

A field receiver is evaluated exactly once. Tuple/layout dispatch and the general loader share that typed value; nested projections preserve source evaluation counts.

The loader accepts `Some(receiver)` only after a dispatcher has emitted that
receiver. Dispatch-only HIR reconstruction passes `None`, leaving evaluation to
the shared loader. Every new entry point must choose according to whether it
has already emitted the receiver, independently of the expression's syntax.
### Statement matches discard continuing arms — 2026-11-05

Statement matches retain a continuing merge for their no-match edge and any continuing arm. A final returning arm does not prove other arms terminate.
## 2026-11-05 — inferred tuple element representation

Unannotated destructuring of returned object tuples panicked on field access;
local tuple materialization erased metadata to Int as well. Numeric projection
also decoded only pointer elements, while destructuring decoded only floats.
The fix retains Type::Tuple separately from the target-width integer handle and
shares fixed-i64-slot decoding. Raw Ptr handles retain their integer ABI.
Lifetime analysis now retains product return/local/projection types, allowing
closed tuple scopes to reclaim allocations without treating returned aliases as
local. Native mixed-value execution and wasm32 nested execution are regression
gates; final results are in the checkpoint record.

### Scalar binary representation boundary (2026-11-06)

Before config templates or fallback operators consume two integer SSA values,
`integer_operands::normalize_integer_pair` aligns unequal physical widths.
The narrower value extends to the wider operand's LLVM width; signedness comes
from protocol membership, and the result retains the wider operand's type.
This handles native enum payloads alongside boxed parameters without knowing
any enum/type names. Equal-width operands and noninteger/vector paths retain
their existing lowering. The native mixed-integer fixture verifies both operand
orders, comparisons, signed negative values and unsigned high-bit values.

## C-intrinsic tier: per-lane disposition (2026-12-05)

27 intrinsics added in the C-intrinsic programme (plan
`.opencode/plans/2026-12-05-c-intrinsic-tier-completion-plan.md`) are **LLVM-lane
operations**. Every other lane must state a disposition rather than fail
generically; the per-name remedy is emitted by
`src/backend/normalizer.rs::lane_hint`, which turns

    intrinsic 'Ln#' is not supported by this backend

into

    intrinsic 'Ln#' is not available on this backend: device lowering not wired
    yet (GLSL.std.450 has this op) — use it in a host node for now

`every_new_intrinsic_has_lane_disposition` pins the table (27 names, positive
floor, hints must name a remedy).

| Intrinsic | LLVM `.bv` | Interpreter | SPIR-V `.abv` / PTX | Webstack |
|---|---|---|---|---|
| `RotateLeft#` `RotateRight#` `ByteSwap#` | `llvm.fshl/fshr/bswap` | yes | no device op — shifts / host node | reject |
| `MulHigh#` `UMulHigh#` | 2x-width `mul` | yes | no widening multiply (32-bit lane) — host node | reject |
| `{Add,Sub,Mul}Overflow#` `{Add,Sub,Mul}WouldOverflow#` | `llvm.s*.with.overflow` | yes | no checked arithmetic — bound by contract, or host node | reject |
| `ToIntSat#` `ToUIntSat#` | `llvm.fptosi.sat` / `fptoui.sat` | yes | conversion is undefined out of range — clamp first | reject |
| `Copysign#` | `llvm.copysign` | yes | no device op — `Fabs#` + sign test | reject |
| `RoundEven#` `Round#` `Trunc#` | `llvm.roundeven/round/trunc` | yes | GLSL.std.450 has them; **lowering not wired yet** | reject |
| `IsNaN#` `IsInf#` | `llvm.is.fpclass` (0x003 / 0x204) | yes | GLSL `IsNan`/`IsInf`; **lowering not wired yet** | reject |
| `IsFinite#` | `llvm.is.fpclass` (0x1F8) | yes | `!IsNaN# && !IsInf#` in the kernel | reject |
| `Ln#` `Log2#` `Exp2#` `Tanh#` `Atan2#` | `llvm.log/log2/exp2`; `@tanh`/`@atan2` libm | yes | GLSL.std.450 has them; **lowering not wired yet** | reject |
| `MemMove#` `MemCmp#` | `llvm.memmove`; `@memcmp` | yes | no byte-ranged memory op in the kernel surface | reject |

"Lowering not wired yet" is deliberate and recorded: the GPU lane's own plan
owns new kernel math, and shipping unverified device codegen for ten
instructions with no device in the working session would be exactly the
"probably fine" the operating contract forbids. The LLVM lane is complete and
fixture-pinned; the device lane gets an actionable diagnostic until then.

## 2026-12-21 · Direct integer literals in LLVM and webstack

Both expression emitters check an explicitly cast decimal literal against its
integer domain before writing an LLVM immediate. Include a directly
attached minus sign in the check. For a representation-only integer cast,
resolve the destination through the casting graph and use the typechecker's
width predicate. A named width refinement can have no registered lane.
Preserve any conversion with actual conversion steps. Emitting first at the
native word width and widening afterward can destroy high bits on wasm32.

This check runs during emission. It does not establish a frontend proof
for unreachable source or change evaluation of arithmetic expressions.
Uncast native-word literals still lack this check. Migrating the wide
constants in the standard float conversion helpers is a prerequisite for
checking every emitted immediate on 32-bit targets.
See the positive and negative controls in `tests/wasm32_parity.rs`.

## 2026-12-21 · Checked cast routes

For each cast visited by typed verification with a known source, compare
the recorded steps with the ordered path in the active casting graph.
Step endpoints, variants and conversion operations must all agree. An
identity path has zero steps. An absent path can represent a named width
refinement without a graph edge. Keep these cases distinct. A rewrite
that changes the endpoints must invalidate and resolve affected paths
before presenting the program as checked.

Typed verification also visits constant expressions, initializer values
and bodies, and callable contracts including watchdog conditions and
fallbacks. A cast with an unknown source cannot carry a resolved route,
even an empty one. Without a route the source may remain unresolved.

The raw cast census reports known and unresolved source types **before**
annotation. Its counts measure what lowering supplies. They do not prove
that all expression types are known, or that emission uses every checked
decision. The raw HIR corpus audit separately requires all pinned Tier 1
and standard library files to be discovered and parsed. Audit new files
automatically and update `tests/fixtures/hir_corpus.txt` when deliberately
moving, adding or retiring corpus members.

The post-annotation census uses the same isolated inputs. Contracts use
the callable parameters over the global environment before body locals
enter scope. Each initializer body gets its own scope. The compiler checks
typed HIR before requested body proofs, including when a late plugin
requires another proof pass. The prover still reads the AST. Later layout
rewrites require a fresh checked program before emission.

When an integer cast has an empty or absent route and the machine widths
differ, LLVM widens a source in the unsigned protocol with `zext` and a
signed source with `sext`. Narrowing uses `trunc`. The destination's sign
does not determine how the original high bit is extended. Widen operands
before arithmetic when the result needs the extra range.

## 2026-12-21 · Checked facts for body proofs

When body proofs are requested, lowering records the range of HIR callables
produced by each top-level declaration. Proof uses the original item index
even after skipping unrelated declarations or unwrapping an export. These
ranges belong to one lowering. Rebuild them with the program after a rewrite.
A name cannot identify two same-named declarations independently.

The first fact consumed is a source convergence gate in a callable
transaction without an explicit invariant. Retrying can bypass the exit
check. A positive fact blocks a single-pass proof or inferred invariant.
It preserves a concrete violation. A negative answer cannot disable the
standalone verifier's AST check. Both checks precede the introduction of
synthetic assumptions for calls. The prover still constructs its arithmetic
and contract obligations from the AST.

The second fact is the scalar model of a single declared result. The
compiler takes it from the declaration's checked HIR range when that
range identifies exactly one definition or transaction with a single
output. The verifier resolves the source signature independently. A
disagreement blocks proof credit and triggers a source-only check for
violations. Absent a checked model, standalone and structured-result
verification keep the source rules.

Boolean input parameters come from the resolved declaration signature.
The verifier uses the same sorts for contract admission, loop obligations,
symbolic discharge and SMT declarations. Body-local bindings cannot
reclassify a parameter. A proof sort describes a logical value and places
no requirement on native storage.

### Checked lexical bindings

Before body verification, the compiler compares each ordinary definition
or transaction with its checked origin. Kind, name and ordered parameter
names and types must agree, including under exports and sync groups.
Any mismatch stops proof construction. The standalone prover still
resolves input models from the source signature.

HIR annotation and typed verification share lexical scope rules. Member
slots shadow global bindings. Parameters shadow slots. Tuple components
require an exact arity match. Each match arm receives its own payload
types, including in its guard. Alternatives retain a type only when all
agree. Unresolved local bindings mask outer names. These rules describe
logical types, independent of physical layout.

Re-annotation clears previous cast routes. A bare callable or owner type
parameter at either endpoint defers routing until specialization. Such a
cast may have a source annotation and still count as missing a route.
The verifier rejects any route attached prematurely, including identity.

### Checked program ownership and boxed integers

`CheckedProgram` provides shared access through `items()`, `hir()` and
`universe()`. Rust callers that previously read public fields must use these
methods. Take ownership with `into_parts()` before editing the AST. Rebuild
the snapshot after rechecking changes. This boundary cannot validate facts
held separately by downstream consumers.

The signature registry marks operations that preserve their first argument
as `FirstArgument`. Other inferred operations can depend on a callback,
collection member or comparison. Checked arithmetic preserves the canonical
left type. A range introduces an integer binding scoped to its body.

The LLVM boxed-word adapter consumes the emitted width before consulting
the logical type. It extends narrow integers according to signedness and
records the new word. The 64-bit slot belongs to this backend representation.
It imposes no storage rule on Briev tuples.

### Opt-in measurements

- `BRIEV_PHASE_TIMINGS=1` adds `hir_timings` lines on stderr. The proof and
  final prefixes identify the two lowering paths. Each line measures lowering
  including frontend checks, annotation, structural verification and typed
  verification in microseconds. A late rewrite can trigger another proof.
- `BRIEV_CAST_CENSUS=1` prints one `checked_casts` line per final checked
  program. Its four disjoint buckets are untyped operands (`unresolved`),
  typed operands without a graph route (`missing`), zero-step paths
  (`empty`) and nonempty paths (`routed`). The unresolved breakdown uses
  operand syntax. The traversal includes callable contracts and bodies,
  globals, constants and initializers. Counts describe the expanded HIR
  presented for analysis. They do not measure backend consumption.
- `BRIEV_CAST_ORIGINS=1` independently writes one JSON line to stderr for
  each unresolved operand or missing route. Look for the label
  `checked_cast_origin`. Use the callable ID or named root kind and index
  together with the zero-based expression ordinal within that declaration.
  The ordinal counts every visited expression, including the contract.
  The Boolean `deferred` identifies typed missing routes involving a bare
  generic endpoint. Count these separately from concrete route gaps.
  IDs and ordinals belong to one lowering. A span, when available, locates
  the declaration. No expression-level source location is implied.
- The ignored library test `measure_named_field_index_lookup_vs_receiver_eval`
  alternates the order of index lookup and full expression evaluation.
  It checks the results before timing and makes no speed assertion.
- For concrete missing routes, the CLI includes `source_category`,
  `source_variant`, `target_category` and `target_variant` from the casting
  graph and the checked type universe. A category describes a lookup.
  It does not authorize a conversion. Substitution clears a cast's cached
  path so the next annotation resolves it for the specialized endpoints.
- The CLI and library validate watchdog conditions and on-fire handlers
  against one lowered program per validation call. Condition errors still
  take precedence. The AST remains the fallback and debug oracle.
- Debug builds and release runs with `BRIEV_HIR_AUDIT` independently
  walk live HIR bodies and contracts after
  liveness propagation. Each root and each indexed direct call target
  must be live. This check skips keep-all programs and does not establish
  completeness of indirect dispatch.
- A collection local that shadows a collection state field invalidates
  type-wide growth-check elimination for both bases. Pre-growth also
  requires an unambiguous name. Remove that restriction once consumers
  distinguish bindings through to emission.
- Nextest discovery lists targets together per package. Inventory, filters,
  execution groups and fallback for ignored tests remain per suite. The
  fixture cache uses the compiler digest. Unix reuses the digest for an
  unchanged canonical path, device, inode, length and change and modification
  timestamps. Other systems rehash. A batch still assumes a stable executable
  between fingerprinting and invocation.

### Counted loops and checked inputs (2026-12-21)

A loop header receives its initial values from the block that branches
to it. Initializers can create blocks. Only the main header resets block
tracking to entry. A versioned loop executes the common prefix once and
evaluates its predicate on the resulting state. Both successors inherit
that state, including local bindings. Only register allocation counters,
width records and deferred preheader allocations are carried forward from
emitting one sibling to emitting the other.

The typed audit reads a borrowed `FactView` of one HIR revision. The
owned `build_facts` API remains available for snapshots. A declared
base Data conversion to an integer may also serve an explicit width
when both endpoints are scalar and the graph has no more specific route.
The conversion remains a graph step. It implies no common object layout.

The conformance sweep asks Cargo for the locked workspace binary on the
first host that needs accelerator imports. Workers share its reported path
or build error for the lifetime of that test process. Each host still
runs a separate check. Missing or conflicting binary paths fail the sweep.

### Tail decisions on the final HIR revision (2026-12-21)

After owned-storage release insertion, shared analysis builds tail
classification and loop eligibility together. A tail call can still require
cleanup, so classification alone cannot authorize loop lowering. LLVM uses
the stored pair and retains its intersections with barrier and iteration
region plans. Earlier ownership analyses read a different revision.

With HIR emission enabled, debug builds and `BRIEV_HIR_AUDIT` compare both
decisions with the reordered AST and compare density and modulo partition
with the original analysis input. Ordinary release emission skips those
three redundant AST analyses. `BRIEV_HIR_EMIT=0` keeps the AST control.

### Shared analysis selection and branch results (2026-12-22)

Dependency graphs, loop shapes, density, modulo partition, global lifetime,
collection growth and pre-growth, and boundary ownership use one selector.
Default release builds evaluate only the HIR producer. Debug and explicit
HIR audits compare both producers. AST mode calls only the AST producer.
The dependency comparison includes cycle members before the existing
empty-graph fallback. Each lifetime producer constructs its own initializer
map only when selected.

An expression-level conditional or match carries a branch result type
only when every arm supplies the same known type. A missing alternative,
unknown arm or disagreement leaves the result unknown. Typed verification
rejects an unsupported annotation. This is a conservative input to cast
resolution and does not add a language-level coercion.

Native test cache keys include the absolute invocation and resolved
compiler paths alongside the executable digest. Identical driver bytes
can select different installation-relative resources.

### Liveness and reclamation audits (2026-12-22)

Default HIR emission selects the HIR definition-liveness verdict directly.
Debug and `BRIEV_HIR_AUDIT` builds compare both the reachable names and
the conservative `keep_all` flag. They also require the complete HIR
reclamation plan to match the AST control. Setting `BRIEV_HIR_EMIT=0`
selects AST analysis. Overwrite-loop planning still uses the AST index.

In release builds without an audit, `BRIEV_DIAG_RECLAMATION` and
`BRIEV_DRIFT_DIR` retain the nonfatal comparison. A mismatch writes
the HIR and AST debug representations to `left.json` and `right.json`
when a nonempty dump directory is supplied and writable. An audit fails
on mismatch even if writing the diagnostic files fails.

### Proof-deficit census (PE-0) — 2026-12-24

`src/proof_census.rs` is diagnostic instrumentation; it must never change
emitted IR or an optimization decision. A per-compile scope is opened at the
start of `compile_program`; the outermost scope reads the environment and
clears the accumulator, and dropping it flushes the report. Nested scopes
join the outer compile and their records are suppressed, keeping attribution
on the outermost compile.

- `BRIEV_PROOF_CENSUS=summary|jsonl|both` (also `1`/`true`/`on` → summary;
  unset/`0`/`off`/`false` → off). Unknown non-empty values enable `summary`.
- `BRIEV_PROOF_CENSUS_OUT=<path>`: JSONL is written to this path (truncated).
  If unset, JSONL lines go to stderr prefixed `PROOF_CENSUS_JSONL `. A write
  failure is a `PROOF_CENSUS warning:` diagnostic, not a compile failure.
- Summary: one line `PROOF_CENSUS schema=1 records=… sites=… obligations=…
  consumed=… proven_unconsumed=… missing_fact=… genuinely_needed=… unknown=…`,
  one `PROOF_CENSUS kind=<k> …` line per observed kind, and a final
  `PROOF_CENSUS status=complete|aborted` line.
- JSONL: one flat `SiteRecord` per line with `schema: 1`, `kind`, `source`
  (`semantic`/`ir_scan`/`structural`), `obligation`, `origin`, `key`,
  `status` (`consumed`/`proven_unconsumed`/`missing_fact`/`genuinely_needed`/
  `unknown`), optional `fact`, `consumer`, `defeated_term`, and `count`.
  Records aggregate by `(identity, evidence)` where identity is
  `(kind, source, obligation, origin, key)`; PE-1 groups by identity.
- `module_summary` records are liveness/floor markers (`ir.functions`,
  `ir.lines`, `census.complete`/`census.aborted`) and `structural` records
  are dispatch/loop observations. Neither is an obligation; both are
  excluded from `obligations` and from obligation status totals.
- Semantic sites currently recorded: guard branches, trap statements, region
  frame enter/leave/iteration sites, accel verdict gates, accel resident
  invalidations, accel work-item-map GPU dispatch (`consumed`, `gpu` in the
  obligation) and CPU batch lowering (canonical `FactId` `consumed` when a
  proven loop descriptor gates the loop; `missing_fact` with the typed
  defeated term otherwise) — plus structural dispatch/loop observations.
  `guard.proven` is
  recorded as consumed by `guard-elimination` and as `proven_unconsumed`
  when a proven guard was not eliminated. The IR scan supplies floor counts
  for loads/stores/div-rem/atomics/allocator/free/adoption across `define`
  bodies; module totals include inlined stdlib/helper bodies and are a floor,
  not per-source attribution.
- The scan is read-only and matches instruction-position tokens inside
  `define` bodies only (declarations, comments and global strings ignored;
  exact callee names; `tail`/`notail`/`musttail`/`invoke` handled).
- The completion marker makes partial output distinguishable: a normal scope
  drop appends `census.complete` (structural `module_summary`); a panicking
  drop appends `census.aborted`.


### HIR fact layer (PE-1) — 2026-12-24

`src/hir/fact_layer.rs` is a revision-bound, sidecar projection owned by
`FactView`; `HirFacts` and `build_facts` remain the legacy projection and are
unchanged. The layer does not emit IR or authorize an optimization by itself.

- A schema-tagged `RevisionId` (BLAKE3) covers the canonical HIR plus
  `FactContext { target, config, abi }`. Every `FactRecord` carries a typed
  `FactId { key, revision }` and provenance (producer, premises, revision,
  target/config/abi). A record from another revision is rejected by
  `is_current`/`status_of` and cannot be consumed.
- Keys are typed (`FactKey::Alias/Ownership/Range { value: ValueVersion }`,
  `Effects/Loop { callable: DefId }`); value keys use stable HIR bindings and
  generations, never bare identifier or type strings.
- `FactStatus` is `Proven | Defeated(BTreeSet<DefeatTerm>) | Unknown`.
  Defeats name the blocking premise (`BranchJoin`, `UnknownCallAt`,
  `LoopBoundWritten`, `RevisionMismatch`, …), and consumers must treat
  `Defeated`/`Unknown` as unavailable facts rather than assuming the
  positive case.
- PE-1 reports conservative alias/ownership/range/effects/loop facts only:
  `Unique`/`Owned` is limited to fresh non-escaping producers; unknown calls
  defeat purity and escape identifier arguments, and settled callee parameter
  writes/escapes project onto caller arguments; address escape and explicit
  `ReleaseOwned` invalidate ownership and range; writes and branch/loop joins
  create new generations (older generations are stale); a loop bound write,
  unknown write/call with a global bound, or non-canonical exit defeats the
  loop fact.
- `ConsumerRegistry` requires an allowed `FactDomain` and current revision.
  `ProofCensus::consume_hir_fact` is the first user: its schema-v1 `fact`
  string is the canonical `FactId` token, and failed/stale/unregistered
  queries record `missing_fact` rather than claiming consumption. The guarded
  `BRIEV_HIR_AUDIT=1 BRIEV_HIR_FACT_AUDIT=1` path exercises this without
  changing emitted IR.


### Canonical loop descriptor and accel CPU batch (PE-3) — 2026-12-24

`src/hir/loop_descriptor.rs` builds one descriptor per uniquely named
reactive transaction from the final HIR revision's fact layer. The
descriptor carries the loop `FactId`, proven/defeated/unknown status, and a
parity copy of the legacy `LoopShape`; it is keyed by stable `DefId` in the
fact layer and mapped to the AST emitter by unique source name only at the
consumer boundary.

- **Parity control.** `LoopDescriptor::canonical_shape()` returns the shape
  only when the loop fact is `Proven`, every settled field agrees with the
  shape (counter, bound, direction, counter-only-writes, purity, swan song,
  carried values), and the shape exists. Mismatch is a conservative
  fallback and is reported as `loop-shape-parity-mismatch`, never silently
  treated as proven.
- **Consumers.** Countdown-loop eligibility and internal counted-loop
  folding use the canonical descriptor whenever its fact and shape agree;
  an explicit mismatch fails closed. Non-accel loops retain the legacy
  `LoopShape` when the loop fact is `Defeated`/`Unknown` because the fact
  still conservatively treats observable calls as potential effects, while
  the accel CPU lane requires proven agreement and otherwise keeps the
  single-item fallback. `LoopShape` remains the parity/lowering
  representation until the remaining loop consumers migrate.
- **Accel CPU batch.** The CPU wrapper resets the counter, loops to the
  canonical bound, calls the single-item `@txn_<name>_cpu` body, stops on a
  non-progressing body, clamps the counter to the bound on completion, and
  performs one resident invalidation after the batch. GPU dispatch stays
  one launch; lane-specific census obligations include `cpu` or `gpu`.
- **Effects prerequisite.** Global array/field writes whose storage root is
  a known state global are recorded as `MemoryAccess::Global`, not
  `MemoryAccess::Unknown`; pointer dereferences and local/parameter storage
  remain unknown. This keeps a loop with array-element writes and an
  independent global bound provable while still defeating a real bound
  write.
