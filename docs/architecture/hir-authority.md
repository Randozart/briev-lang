# Where Briev establishes and checks compiler decisions

This is the target architecture for the [compiler roadmap](../ROADMAP.md). The [execution plan](../plans/2026-12-26-195257-native-stability-hir-programme.md) sets the order for migrating existing paths. [SPEC §2.5](../../spec/SPEC.md#25-semantic-transparency-and-declarations-of-intent) defines the obligations visible to programmers.

## Full HIR migration

Full semantic HIR is the destination. Migrate one decision at a time and
record three milestones separately for each supported language construct.

1. **Completeness.** Checked HIR preserves all semantically relevant inputs,
   including declaration identity, evaluation order, control flow, observable
   effects, written contracts and strategy constraints. Count unsupported
   cases. A placeholder cannot certify coverage.
2. **Authority.** Each decision has a designated producer and named consumers.
   Checking, interpretation, optimization and emission agree on declaration
   identity and the applicable value version. Missing evidence cannot license
   a transformation. A target may choose any representation consistent with
   observations and explicit constraints.
3. **Exclusivity.** Retire competing semantic AST paths after differential
   tests and deliberate disagreements verify the replacement. Keep the AST
   for syntax, source diagnostics and tooling. Retain independent checks
   capable of detecting faulty lowering or invalid proof consumption.

These milestones apply to semantic decisions even when a backend still
traverses syntax to emit code. The AST may locate the source of a decision.
It must eventually cease to supply a competing answer. Track each bridge
using the [migration inventory](#persistence-and-migration).

### Declaration coverage inside callable bodies

The [ownership projection](../../src/hir/ownership.rs) inventories declarations
even when they have no reads. The [fact layer](../../src/hir/fact_layer.rs)
records uses with a known value version. Compare their declaration keys on
the **same lowered body**. A write can change the generation without changing
the declaration. Repeated names in nested scopes can denote distinct keys.
An unknown ownership record remains boxed and grants no proof of unique
storage or release. This is a conservative compiler decision, not a layout
requirement on the language.

The [first comparison](../plans/2026-12-29-002220-full-hir-declaration-coverage.md)
targets locals, loop items and pattern bindings in expression blocks. It
does not establish cross-pass identity. For that step, inventory the callers
of the early pointer check. Prefer a shared checked body where diagnostics
and phase ordering permit it. Otherwise project lexical bindings explicitly
through lowering, including generated and duplicated occurrences. Retire
`ArmBindings` only when all those paths resolve correctly and a deliberately
swapped declaration is detected.

## Current boundary

The parser and AST carry source spelling and spans. [Frontend expansion](../../src/hir/frontend.rs) covers early syntax stages. The checked programme builds semantic HIR from the final typed AST revision as described in [incremental compilation](incremental-compilation.md). An early projection cannot authorize transformations after a late rewrite. [HIR identities](../../src/hir/ids.rs) are allocated during lowering. Their numeric equality across compilations does not establish identity. The [fact layer](../../src/hir/fact_layer.rs) already models versions, domains, invalidation and consumers. Strengthen those boundaries before introducing new storage for facts.

A successful parse or checked AST does not prove a generated comparison has compatible widths. Likewise, a valid LLVM module says nothing about whether it used the right shadowed binding. The two independent checks below address different failures.

### Reactor identities and memory effects

As of 28 December 2026 the [fact layer](../../src/hir/fact_layer.rs) retains
entry identities from reactive preconditions during effect collection.
Only generation zero for globals and the callable's own parameters crosses
that boundary. Global generation zero identifies a declaration across
callables. It says nothing about whether the value changed. Writes and
unknown effects remain independent reasons to reject a stable bound.
The guard counter, global bound, update read and assignment target must
each have matching identity evidence. A missing occurrence defeats the fact.

Reading a pointer and reading through it are separate effects. A pointer
index write can affect storage outside the binding. Keep that write unknown
until provenance proves its destination. A direct array index can still
resolve to the global array. Evaluating actual arguments records their
reads. Propagation also retains the callee's parameter identities, so
reordering or rebinding cannot authorize an argument-only LLVM attribute
or selective cache retention on its own. See the [disproofs](../plans/2026-12-28-104630-hir-alias-provenance.md).

The [pointer write analysis](../plans/2026-12-28-123030-hir-pointee-writes.md)
keeps the formal index of a direct dereference or pointer index store
inside the call graph. Each call site translates that index to its own
parameter positions. The fixed point unions all sites, including recursive
permutations. Any assignment to the pointer binding anywhere in the
callable, including on a backedge, defeats that precision. So do opaque
effects, escape and unresolved forwarding. The public effect summary
still reports an unknown write for downstream consumers.

Only HIR value invalidation uses the narrower evidence. An integer actual
can retain a fact when neither its binding nor its storage is affected.
Taking the address of a local or a direct aggregate element exposes the
root declaration. A later assignment replaces contents while previously
issued addresses may still exist. Exposure accumulates across branches
and loop header discovery. Even an overwrite with a known literal cannot
restore a usable range until the compiler can prove the last alias dead.
Pointer and aggregate arguments remain conservative.

### Local copies and last use

The [local lifetime proof](../plans/2026-12-28-160722-hir-local-pointer-lifetime.md)
separates the identity of an argument binding from the formal pointer
whose value it copied. A direct typed pointer copy carries the latter
through further copies and reordered direct calls. Assignment to a copy
or an unresolved binding write defeats precision for the whole callable,
including earlier uses reachable by a backedge. Public unknown writes
remain in place.

A separate check accounts for every use of a direct local integer address
in a closed body. The [structured proof](../plans/2026-12-28-173615-hir-branch-loop-borrows.md)
charges borrows, copies and reads to their outermost statement. Each
guard, literal or wildcard match arm and unmodified integer range loop
has its own lexical bindings. Uses accumulate across all arms, including
the selector and bounds. Pointer bindings cannot change between iterations,
so one traversal covers every backedge. Retirement happens only after the
whole statement, including the zero-trip path. Shadowing, pointer reassignment,
pattern bindings, hidden calls, unsupported transfers, aggregate storage
and casts prevent retirement.
HIR retirement requires an ordinary definition with trivial predicates
and no watchdog. Ending the borrow leaves the old generation defeated.
Only a fresh assignment can establish another range. An alias used later
keeps the intervening overwrite exposed.

The early [pointer checker](../../src/analysis/pointer_safety.rs) supplies
declared parameter types and lowers a body on demand for a suspected
top-level return. It shares the [structured transfer](../plans/2026-12-28-193409-typed-return-provenance-batch.md)
with HIR. Its boolean result only discharges that diagnostic. It cannot
retire storage, authorize an optimization or excuse a nested escape.
A scalar match result needs a supported selector, guards and a scalar
result on every arm. Expression blocks evaluate their result before
restoring the enclosing checker and elaborator bindings.

The early escape analysis tracks potential origins through match results,
pattern bindings, nested loop and guard declarations, and block assignments.
The pre-guard pass lowers each relevant definition or transaction once
with the standard HIR callable constructors. The revision owns one ID
supply. Parameter keys carry the actual callable ID. Escape analysis,
mutable overlap and scalar borrow checks share that callable and the
declaration projection of its use map. Scratch effects and ownership facts
expire with this check. IDs do not survive a Typed edit or guard elimination.

The [pre-guard declaration index](../../src/analysis/resource_effects/declarations.rs)
reserves a DefId even when a body needs no pointer analysis. It traverses
exports, sync groups, cells, type members and inherent implementations.
Each selected body records the compatible targets at each HIR call node.
Scope, bounded rest arity, declared receiver type and receiver offset
constrain the candidates. A receiver binding is identified by its HIR key,
so a nested local of the same name expires with its scope.

The [checked call projection](../plans/2026-12-29-153652-checked-dispatch.md)
bridges one immutable check and its pre-guard lowering. The checker records
a member's owner, declared parameter types and validated receiver offset.
Lowering matches the live expression by address and assigns the evidence to
its NodeId. Only a unique declaration matching that owner, name and signature
can narrow the candidate set. The [HIR call target](../plans/2026-12-31-121319-checked-constants-methods-policies.md)
pairs the declaration ID with the receiver offset. The written arity
must agree with both. Match the declared signature before substituting
owner arguments. A distinct overload no longer obscures a checked
signature, but duplicate signatures and conflicting observations cannot
select one declaration. Pointer analysis consumes the target only in
that pre-guard revision. Later typed HIR still needs fresh evidence to
select between conflicting result types. The temporary map dies before elaboration.
Final HIR checks the current owner for a declared member using the same
suffix removal as the checker. Only a missing declaration permits lookup
of the original suffixed intrinsic. Re-annotation after a declaration
edit must invalidate any stale result.
The [shared member checker](../plans/2026-12-29-161657-borrowed-member-dispatch.md)
borrows the original statements of cell transactions and definitions,
object members, operators and trait defaults. The context needs only the
member name to qualify diagnostics. Checking a temporary copy would lose
the original occurrence even when the source span is identical.
Cloned expressions cannot identify live source occurrences. Missing or
conflicting evidence leaves structural analysis in charge. Never infer a
scalar or fresh return from an unresolved receiver or a shadowed direct call.

[Member result typing](../plans/2026-12-31-095913-graph-edit-profile-hir.md) shares the checker's receiver
eligibility rule. A written argument for every parameter is valid even if
the first parameter has the owner type. Omitting one requires an owner
or Self parameter. Its spelling alone proves nothing. An applied object's
arguments specialize its declared result before cast resolution. Conflicting
results, incomplete owner arguments, method-local generics and variadic
declarations cannot establish a result on this path. This is type evidence
only. Selecting a declaration still requires dispatch evidence. The session
compares receiver eligibility as part of the method table, and typed
verification recomputes results from the current declarations.

The [function value pass](../plans/2026-12-29-165215-hir-function-values.md) follows
single-binding, unmodified lets in the outer statement list of a free
definition or transaction. Each copy maps a lexical declaration key to a
unique free, fixed-arity, non-generic definition. Calls match by binding.
A conflicting local target name, reassignment, address use, other escape,
opaque body or lossy round trip blocks substitution. The frontend projects
direct calls and removes their call-only bindings before restarting the
check with fresh evidence. Each restart removes at least one declaration.
Typed callbacks and both native routes therefore see checked direct calls.
Standalone resource analysis performs the same projection locally.
The pre-guard preparation pass also supplies the replacement bodies.
After successful signature checking the driver takes those edits, drops
the old revision before applying them and restarts before deriving
summaries. The immutable checker still checks the projected body. An
earlier type error prevents mutation.

Unresolved function values have no edge to a same-named free declaration. Checked
signatures and lexical parameter or local signatures establish possible
reads through pointers and slices, and writes through mutable ones. The
standalone projection also follows local copies of callback parameters.
The result remains opaque and the call potentially observable. The region
walker declines a precise proof at a value call. This does not resolve
dynamic targets or prove which globals a callback may access.

The [effect graph](../../src/analysis/resource_effects.rs) propagates global
access and observable effects to a fixed point. Each edge maps formal
reads and writes back through actual storage roots. The preparation scan
selects every body mentioning a global identifier. HIR excludes resolved
locals from global reads and writes. The binding projection records
assignment targets by occurrence, including arrow assignments and
expression blocks. Resolve those places after pointer roots converge.
Rebinding a local pointer writes its binding. Indexing through the pointer
can write any of its possible pointees. A pointer field alone cannot prove
its pointee belongs to the enclosing object. Opaque and unprepared bodies
retain conservative AST fallbacks. Observability and the scalar edge
shortcut still depend on syntax.

The [affine migration](../plans/2026-12-29-223304-hir-affine-region-joins.md) shares the
prepared HIR body with resource analysis. Full region analysis prepares
all non-member bodies, including scalar forwarders. Base-only requests
retain the cheaper preparation filter. A name selects a candidate and the
call occurrence must have exactly that declaration as its unique direct
target. Ambiguous, variadic and dynamic calls cannot borrow a candidate's
proof. A standalone guard gets its own HIR expression and cannot borrow
a body's IDs. A guard containing an assignment loses region precision.

At a branch join, intersect HIR write occurrences with the lexical keys
live on entry. An inner declaration with the same spelling cannot
invalidate an outer offset. Before entering a loop, invalidate those
same bindings to account for back edges. This conservative transfer also
applies to single-trip loops. Index casts lose their affine value and
pointer casts lose their unit of indexing until checked conversion facts
can justify reuse. The evaluator still stores current values by scoped
name. Its declaration keys are local to one preparation revision.

The [region pass](../../src/analysis/array_regions.rs) invalidates rebindings
inside nested expressions at scope joins. An opaque indexed access or
dereference makes the summary incomplete even if another access to the
same array has a precise range. A local fixed array declared without an
initializer has private storage for this analysis. An element write does
not rebind the array. See the [failure cases](../plans/2026-12-29-183252-hir-authority-and-native-qualification.md).

Calls without pointer inputs can use
the cheaper scalar edge scan. The name-only API unions declarations after
convergence. The region walker refuses a complete proof for ambiguous names
and their callers. The public namespace forbids overloading. When duplicate direct declarations
reach analysis, retain all compatible candidates regardless of source order.

A fresh pointer result requires every target to prove a new allocation.
The current proof accepts a direct allocation or an unchanged local
allocation returned after element initialization. Rebinding, early returns,
opaque calls and unknown dispatch block this proof. Each successful call
site has a distinct heap root. This is local overlap evidence only.
See the [identity plan](../plans/2026-12-29-143423-hir-callable-effects.md).

Address-of a pointer or slice root follows the pointee, while address-of a
value root retains the binding's storage origin; unknown shapes keep both
possibilities rather than weakening an escape diagnostic.

The [mutable overlap checker](../../src/analysis/pointer_safety/overlap.rs)
borrows the same body and use map. It keys local storage and pointer copies by
declaration, heap sites by expression identity and top-level storage by name.
Conditional rebindings add possible roots. Different offsets for one root
widen to an unknown offset, so a cycle cannot enumerate an unbounded range.
Two direct writes can use distinct, checked constant element offsets as
evidence. Calls still compare entire roots for parameters marked written by
the resource summary. That summary does not establish a write extent.
The union can overstate overlap across exclusive paths. An unresolved pointer may overlap any known root. Casts
discard element offset evidence while direct integer copies of cast addresses
retain their possible origins. This pass supplies diagnostics only.
See the [overlap experiment](../plans/2026-12-29-093813-hir-alias-overlap.md).

Closures and lambdas are not independently checked by this
pre-guard pass, and version-sensitive effects remain with the shared fact
layer. Loading an integer through a copy can return the contents safely.
Returning the address, casting it to an integer, or loading another pointer
retains the original checks. State stores and mutable overlap checks are
independent. See the [checker tests](../../tests/pointer_slice_mutation.rs)
and the [migration plan](../plans/2026-12-29-070510-hir-pointer-origin-identity.md).

### Loop binding boundary

The checker and operator elaborator share loop entry and exit. They
evaluate the iterable in the surrounding scope. Both remove entry
facts about written roots before checking a backedge, and only stable
entry facts and proved exit bounds survive a possible empty loop.
Both passes treat a bare integer count as a half-open range. For
literal half-open ranges, one non-nested intrinsic integer update can
preserve positivity. The checker bounds the number of updates before
the last body entry, then checks the endpoints of a monotone addition,
subtraction or positive multiplication using checked 32-bit arithmetic.
Overflow or missing evidence abandons this proof. A skipped update can
only reduce the number of steps. This fact applies at the loop header
and does not establish a positive value after the final update.

The current name-based write set can conservatively lose evidence for
an untouched outer declaration when an inner declaration uses the same
name. Resolved HIR declaration identities should replace this approximation.

The interpreter restores body declarations per iteration and the item at
loop exit. LLVM restores displaced bindings and their temporary types.
Assignments to surrounding variables still reach those variables.
[Regression tests](../../tests/guarded_lexical_bindings.rs) exercise
both native emission routes and the interpreter.

## Decision flow

```mermaid
flowchart TD
    A[Source and syntax AST] --> B[Resolve imports, env and lexical bindings]
    B --> C[Elaborate and lower final typed revision]
    C --> D[Semantic HIR with identities and control flow]
    D --> E[Effects, ownership, access regions and progress]
    D --> F[Contracts, ranges and proof obligations]
    E --> G[Validated facts and their dependencies]
    F --> G
    G --> H[Semantic reflection and interface summaries]
    G --> I[Legal lowering choices]
    I --> J[Target selection and value representations]
    J --> K[Verify emitted values and physical requirements]
    K --> L[Native, Wasm, accelerator and hardware artifacts]
    G --> M[Diagnostics and explanations]
    K --> M
```

Internal checks may run repeatedly. Each scheduled language observer runs once at its milestone. Each result belongs to a specific revision and set of premises. A changed input triggers fresh evaluation of dependent decisions. No later physical result can justify the premise used to select that same result.

## Ownership of decisions

| Question | Authority | Consumer and failure behavior |
|---|---|---|
| Which declaration does this use reference? | Resolver and elaborator, projected as a declaration identity | Checker, interpreter, HIR and storage selection agree. Reject missing or out-of-scope uses |
| Which value reaches this point? | HIR transfer on continuing control-flow edges | Recompute or discard stale ranges and initialization facts at joins |
| Can the call retain, mutate, suspend or exit? | Transitive effect and ownership summary with explicit external assumptions | Reclamation, concurrency, reflection and lowering preserve all feasible effects |
| Are the accesses independent? | Rooted, versioned regions with offset, stride, extent and access kind | Unknown overlap declines a rewrite. A required disjointness contract needs proof |
| Does the guarantee hold here? | Proof result plus its preconditions, path and dependency set | Consumer checks applicability before removing work |
| Which realizations are legal? | Frontend lowering decisions, constrained by ABI, metadata and strategies | Target machinery selects among legal implementations using target cost information |
| How was this particular operand emitted? | Function-local emitted definition and representation | Reconcile operands at the boundary or diagnose an unsupported conversion |
| Did the selected implementation satisfy its requirements? | Independent final verification and resource evidence | Reject broken hard obligations. Explanations report the actual decision and evidence |

The HIR can contain unknown or conditional facts. A verified programme need not have answered every possible optimization question. Preserve the general path when optional evidence is incomplete. An unresolved semantic requirement, unsafe ownership ambiguity or mandatory resource guarantee cannot be bypassed this way.

## Range pattern evaluation

[Dynamic ranges](../../spec/SPEC.md#1131-dynamic-range-patterns) retain
two expression nodes. Collect reads and effects for both before installing
arm bindings. Effect summaries include potential reads even when an earlier
alternative can win. Runtime dispatch must skip those reads on a hit.
Both LLVM entry paths share the interval and alternative control flow.
A terminating bound has no result register. The condition builder resumes
in a block without incoming edges so other branches remain well formed.

The checker uses the subject type once and shares operand admission with
binary comparisons. For a stable integer interval, a proven lower test
lets the next arm assume the complement of the upper test on a miss.
Only the coverage query receives that fact. Shadowing masks outer facts.
Stop before a guard or an unstable expression can change the operands.
Generalizing this proof requires resolved binding identity and evidence
that the relevant versions survive each path. See the
[execution plan](../plans/2027-01-01-143218-dynamic-range-execution.md).

## Bindings and flow

In the [guard example](../../spec/SPEC.md#112-when), the first assignment updates the existing integer. The later Boolean declaration introduces a different identity. On block exit, remove the Boolean from lexical lookup while carrying the updated integer along the taken edge. Join that version with the skipped path. Restoring a saved copy of the complete pre-guard state would lose the write and could resurrect a consumed resource.

1. Resolve initializer reads in their proper scope, including tuple and pattern binders, overloaded operators and references captured by tasks.
2. Keep scope membership separate from mutable value and ownership state. A shadow never inherits a previous binding's storage simply because the strings match.
3. At a join, include every path that reaches the use. Preserve conditional evidence when supported. Otherwise keep only universally entailed facts and conservatively track possible consumption. Keep exits and cleanup separate.
4. For loops, establish header versions for carried values before proving the body. Preserve zero-trip, break, continuation and return behavior. A preheader range needs a preservation proof before reuse at a later iteration.

**27 December 2026 implementation boundary.** Operator elaboration, the checker and both LLVM paths now use the same [guard declaration stack](../../src/ast_helpers.rs). Each depth remembers the displaced binding on the first declaration of a spelling. Reads in an initializer still resolve to the previous declaration. An outer assignment before the shadow remains visible through its address. Guarded reassigned declarations use their own slots. An inlined member starts a separate declaration stack so its locals cannot enter a caller’s guard or duplicate the member’s predeclared slots. Exiting a guard restores lexical metadata without rewinding emitted register facts or counters.

The checker discards name-based facts about the local and joins possible consumption across continuing edges. A terminating edge contributes no later use. A shadow’s own consumption does not escape its frame. This implements the guarded lookup rule before final HIR exists. Each walk still constructs its own frames. H1 remains open until all consumers share durable declaration identities across elaboration and lowering.

[Guarded binding controls](../../tests/guarded_lexical_bindings.rs) cover the immediate mismatch. [Loop-header evidence](../plans/2026-12-26-164912-auxv-range-failure-triage.md) records why the observed negative-load failure required a scalar control independent of memory.

## AST emission and proof identity

The [analysis driver](../../src/backend/mod.rs) runs registered HIR reclamation in both emission modes. It supplies tuple placement, region frames and the plan used by overwrite analysis. The AST walk independently builds constraints for audit runs. As of 27 December 2026 both graphs use [the same copy transfer](../../src/analysis/reclamation.rs). Distinct nodes borrow disjoint slots. The destination accumulates aliases, known constants and inexactness even when the first set changes. A self-edge adds nothing. The [tree oracle](../../src/analysis/reclamation/solver_tests.rs) independently checks alias propagation, and explicit expectations check late constants and self-edges. A change of emitter cannot substitute empty lifetime plans.

Both graphs use [shared memory reads](../../src/analysis/reclamation/storage.rs).
A raw read sees every field. A field read sees raw writes and that field.
The epoch filter applies before aggregation. When the number of roots
covers the graph's page count and at least two roots are present, combine
the input pages in one temporary bitmap, then recover the sorted sparse
set and exact cardinality. A page outside the estimate restarts the sparse
union from immutable inputs. No bitmap survives a read. The opt-in work
report separates successful bulk source pages (`bulk_read_pages`) from
pairwise union pages (`source_pages`). The [experiment](../plans/2026-12-31-142237-initializer-cost.md)
also records why per-reader alias snapshots were rejected.

The [HIR worklist](../../src/hir/reclamation/worklist.rs) must wake every
consumer of a growing output, including an interior address whose base
became known after a reader ran. Memory writes separately notify readers
of affected roots. Syscalls and escape observations consume the fixed point
after solving. The cyclic comparison retains the original 96 graphs and
adds 96 that can generate interior addresses.

The paired [statement walk](../../src/backend/llvm/emit_hir_stmt.rs) gives an initializer or assignment both its source and its HIR value. In AST opt-out mode, [value routing](../../src/backend/llvm/emit_expr.rs) retains HIR for expressions containing division, remainder or an allocation site with an explicit-free proof. Routing alone confers no proof. The consumer queries the actual expression and its operands. A neighboring dividend can still require signed arithmetic. Unpaired AST expressions and unsupported conversions retain conservative behavior. This boundary leaves other AST paths available for comparison.

## Proof lifecycle

A reusable decision needs the producer revision, typed subject and value version, program point, path, predicate, evidence strength, assumptions, dependency identities and invalidation events. Keep evidence about an assumed foreign interface distinct from an independently checked body. These are conceptual requirements. Reuse existing representations wherever possible.

For call results, verify all reachable return sites, substitute actual arguments, establish the precondition and include nested callee dependencies. Reject circular self-justification. Invalidate affected facts after aliased writes, address escape, unknown calls, suspension, provider replacement and changed external premises. Never turn a bounded exploration into an unrestricted proof.

A descriptor, diagnostic, cache entry and optimizer consuming the same predicate must point to the same decision. In particular, a refusal to prove non-retention must be visible to reclamation and explanations. Count unsupported queries separately from successful proofs of absence.

### When a parameter bound is usable

A definition's declared precondition is a caller obligation. The [call gate](../../src/typechecker/mod.rs) can record a proven verdict, reject the call or permit it under a migration policy. Merely reaching code generation does not establish a proof. In the [warning-policy regression](../../tests/contract_gate_parity.rs), a negative argument reaches a body declaring a nonnegative input. Signed quotient and remainder remain observable.

For a shared body, require evidence covering every possible entry, including externally callable and indirect paths. A proof for one call can only license a specialization restricted to that call's premises. Retain the original path for unresolved entries. Invalidate evidence when the actual arguments, guard, binding version, target definition or entry set change. Policy determines admission and cannot replace evidence.

## Emission and verification

Record the emitted definition, actual physical type and width, logical identity and relevant representation properties together within the function's lifetime. Constants, parameters, calls, loads, phi inputs and aggregate projections need equivalent treatment. Resolve legal representations through the type universe, casting graph and ABI machinery. No global width rule follows from one failing comparison.

With `BRIEV_PHASE_TIMINGS=1`, [compiler work counters](../../src/compiler_work.rs) report complete bytes passed through width harvesting, starts at offset zero, buffer shrinks and recognized register definitions per LLVM emission. Compare with the returned IR length. This ratio measures total parsing relative to output. It does not identify which buffer was replayed. A new body can restart a cursor without a shrink. Ownership totals add the work of individual roots across workers. They distinguish set unions that added facts from all unions, count source pages and separate pending extensions from newly enqueued nodes. These counts never authorize a rewrite.

### LLVM instruction fragments

A width query consumes complete lines from one output stream. Before emitting a candidate insertion operand or probing match arms, the [backend](../../src/backend/llvm/mod.rs) reads the parent through the last complete newline. The temporary fragment starts at offset zero inside the active function. The [width channel](../../src/backend/llvm/context.rs) saves the first prior fact for each register touched, including overwrites and removals. Committing a nested fragment preserves the oldest value for any enclosing rollback. Discard restores the entry epoch and facts. Neither case rewinds the parent cursor or the allocator for new register names. Accepted operand text joins the parent and is eligible for ordinary suffix reading.

Generated view helpers, closures and definition bridges start with an empty function context. Their cursor starts at the end of the completed module prefix immediately before writing the new `define`. That header still advances the epoch. This requires an append-only prefix and cannot be inferred merely from a buffer's length after arbitrary edits. These rules cover the identified streams. They do not make HIR responsible for physical widths or guarantee that every other temporary emitter is migrated.

The [work regressions](../../tests/frontend_timings.rs) bound total parsing on small programs. [Backend tests](../../src/backend/llvm/tests.rs) check nested discard, overwritten facts, split definitions and agreement with fresh reads. Keep those controls when replacing text queries with typed results.

For [#335](https://github.com/Randozart/briev-lang/issues/335), the report describes a zero extension to i32 followed by an equality use at i64. Trace the defining instruction, recorded value and both operand conversions. Check the first divergence before choosing a repair. Pin all four truth pairs and both operand orders. Verify the generated module before optimization, inspect optimized IR and run the actual rendered interaction. Forcing a stale width must fail independently of application output.

For resource checks, separate semantic allocation from the heap operations introduced or removed by lowering. Include generated helpers, nested work and simultaneous lifetimes in physical bounds. Verify after specialization and final lowering. An unknown maximum is insufficient for a numerical guarantee. A query may report eliminated storage without causing materialization.

## Accelerator example

The [accelerator inventory](accelerator-hir-inventory.md) records the current projection and bridge boundary. A user-selected import alias cannot control legality. For a counted CPU fallback, [loop descriptors](../../src/hir/loop_descriptor.rs) must establish the same induction identity and compatible width, exactly one unit step on each continuing edge, stable bounds and nontrapping residual conditions, valid array extents and no observable intermediate counters. Check interfering writes and host/device invalidation independently.

A stalled transition must remain stalled. Zero trips must preserve published negative bounds. Reject an extra reset, a volatile or escaped counter, an unstable guard or a lost cleanup. Only a complete certificate makes the shared counted emitter eligible. Compare cost after proving equivalence. A failed performance hypothesis leaves the existing implementation available.

## Persistence and migration

The reuse key records resolved inputs and outputs, including absence, configuration, target, toolchain, selected provider, default provider surface for inferred interfaces, and body dependencies for inlined code. Compare fresh and warm builds after relevant and irrelevant edits. See [verified reuse](../../spec/SPEC.md#236-explanations-and-verified-reuse-staged) and [environment substitution](semantic-transparency.md#9-environmental-dependencies).

For each migrating decision, maintain one inventory row with location, fact domain, producer, consumer, legacy source, reason for any bypass, positive coverage floor, negative fixture, target coverage and retirement criterion. Include direct AST walks, HIR-to-AST projections and name-based lookups. A syntactic visitor used only for source diagnostics is legitimate. Classify its purpose before proposing removal.

| Boundary | Replace when | Retire only after |
|---|---|---|
| Name-based semantic lookup | Every use has its resolved binding and relevant version | Shadow, branch, closure and consumption controls agree across consumers |
| Backend semantic reconstruction | Shared HIR supplies a decision or explicit refusal | Differential execution and forced stale-premise checks cover every migrated case |
| Register-name representation maps | Writers and readers use actual function-local definitions | Cross-function reuse, ABI and cross-target IR checks detect injected disagreement |
| Old syntax support during migration | Replacement is available to every affected target and tool | Active sources, formatter, highlighting, examples and diagnostics migrate together |
| Repeated whole-program analysis | Dependencies are complete and reuse is profitable | Cold/warm differential edits, invalidation controls and bounded retention pass |

Run old and new decisions side by side for diagnosis before switching. Resolve differences against language behavior and interpreter controls. Keep the safe general fallback. Remove a redundant implementation in a separate reviewed change only after its consumers are accounted for. Preserve rationale and refusal tests. If evidence fails, withhold the new selection and retain the failing case.

## Prior art and continuity

The [proof inventory](proof-efficiency-inventory.md) and [pinned research](optimization-prior-art.md) motivate independent checks from Rattle, value-bound loop reasoning from Goose, transfer legality before cost from Vx and guarded resolution from Plush. [Blood](blood-provenance.md) informs interface dependencies, arena refusal tests, deterministic verification and simulation. The [earlier proof programme](../plans/2026-12-24-102621-proof-efficiency-programme.md) supplies the original PE-0 through PE-9 rationale. The new roadmap measures coverage, consumption and retirement separately so a fact producer alone cannot count as a completed optimization.

## Batch A inspection, 26 December 2026

### Comparison boundary

The [integer operand adapter](../../src/backend/llvm/integer_operands.rs)
receives both AST and HIR binary expressions. In #335, the argument was
boxed to a wider ABI word than its target integer carrier. The local
comparison result was extended only to that carrier. Choosing a width
from either operand then failed on the other. Before pair promotion,
use the existing boxed-scalar provenance and emitted-width conversion
on each comparison operand. The conversion records its result. Leave
arithmetic and noninteger operands on their established paths. No change
to the casting graph, ABI or application is needed.

This still relies on the existing function-local boxed parameter set.
Retire the adapter when emitted arguments carry their logical and physical
representations together and mixed-width tests pass without it.

### HIR boundary inventory, initial sample

Static inspection of [expression emission](../../src/backend/llvm/emit_expr.rs),
[statement emission](../../src/backend/llvm/emit_stmt.rs) and
[inserted statements](../../src/backend/llvm/emit_hir_stmt.rs) found the
following distinct cases. These rows describe code paths, not measured
execution counts. Before retiring a path require at least one reached
fixture per row and demonstrate the corresponding negative control.

| Consumer | Current source and purpose | Control before migration |
|---|---|---|
| `emit_hir_expr` address-of | Reconstructs a place for a common address emitter | Check an indexed place with a side effect. Reject duplicate evaluation and lost root identity |
| `emit_hir_expr` block | Preflights child statement conversion before output | An unsupported later child must fall back without duplicating earlier effects |
| `emit_let_insert_statement` | List construction converts an expression for contextual element typing, despite the older module overview | Check empty and typed list inserts plus exactly one paired release. Reject wrong element width |
| `ArrowOperand::to_ast` | Clones the paired source operand for output. It does not reconstruct syntax from HIR | Preserve observable print order and exactly one evaluation |
| `hir_stmt_lossless` | Refuses inline definitions and unsupported statements as reconstruction inputs | Require source fallback or an explicit refusal. Never synthesize a missing body |
| `emit_hir_pattern_condition` | HIR-native pattern dispatch. A comment mentioning conversion is not an executed conversion | Count as a negative control for a textual census and verify nested bindings |

Next measure reached branches and refusal reasons. Keep user-visible
syntax provenance distinct from places where an AST projection must
rediscover types, regions or effects.

### Demand for interprocedural resource summaries

The concurrency gate requests the complete effect map on the first pair
whose sampled preconditions may overlap. The thread gate requests its
own map after pin validation and effective placement find reactive work
on distinct workers. Effective worker zero includes unpinned and
explicit-any nodes. Each map belongs to its own phase inputs, including
the arena set after allocation placement. The thread gate still checks
live guard reads and ordered sampling independently.

The AssemBLOCK profile on 2026-12-26 measured both full region walks
with zero consumer pairs. To compare with eager analysis, call the
supplied-map entry points on identical phase inputs and compare all
diagnostics and placements. The regression tests pair an unused
supplier that panics with positive supplier counts for real pairs.

### Sharing one check revision

The [check pipeline](../../src/pipeline.rs) borrows the unchanged post-plugin
items through [Advisories](../../src/analysis/advisories.rs). Watchdog,
termination and casing inspect structural HIR before the owner is consumed.
The [checked constructor](../../src/hir/lower.rs) still checks unsupported
forms, annotates types and casts, and runs structural and typed verification.
It measures lowering separately from time spent on intervening diagnostics.
With HIR advisories disabled, the final check still lowers and verifies once.

[Build](../../src/compile.rs) also shares structural HIR with the typed audit
and snapshot. The owner expires before typed rewrites. Later watchdog, proof
and final emission revisions require independent validation. The debug
comparison still rebuilds from source. Counts and limits are in the
[measurement record](../plans/2026-12-29-102422-checked-advisory-owner.md).

### Derived address evidence · 30 December 2026

Arithmetic, bit operations, pointer offsets and differences carry possible
allocation origins from their operands. Comparison results carry none.
Raw and atomic loads may publish any indexed child of a possible base.
None of these derived values identifies an exact allocation or proves a
free. Both solver schedules must agree. The native control in
[allocation lifetime](../../tests/allocation_lifetime.rs) requires a
region record when an offset address reaches external state.

### Allocation lifetime certificates

The allocation lifetime pass runs after release insertion and creation of
the revision-bound fact layer. It consumes declaration identities for
reads and writes and resolved callable IDs for summaries. It derives
path-specific pointer origins and release obligations from the body
transfers. An allocation expression identifies a site. Each execution
can create an object with its own obligation.

At a join, every potentially live or escaped object remains represented.
A pointer can discharge an allocation only when the incoming paths owing
that object agree that the pointer denotes it. Null refinement and field
coverage require an exact origin. Each logical negation swaps the null
and non-null edges of an established zero comparison. Compound predicates
remain opaque to this refinement. Re-executing a site with an outstanding
instance invalidates record elision for that site. Unsupported operations
and transfer exhaustion prevent publication of affected optional facts.
The region runtime continues to track those allocations. Required
ownership and resource checks run independently.

An indexed read with an uncertain base or subscript propagates possible
children from the tracked heap for escape analysis. It grants no exact
origin or release coverage. Only a literal identifies a constant slot.
A cast around that literal may change its value. Pointer casts and native
address carriers still support linked structures, subject to the known
cast route. A narrow result cannot discharge the original obligation
through a comparison with zero.

### Callable summary reuse · 27 December 2026

Within that single immutable HIR revision, the [lifetime pass](../../src/hir/allocation_lifetime.rs)
starts at the same top summaries and evaluates every callable once.
Each transfer records every direct summary lookup, including missing
entries. A reverse index maps each callee identity to reader positions
in the fixed callable slice. Each transfer replaces its edges even when
its output stays equal. A changed summary schedules each reader for the following
synchronous wave. No transfer can observe a partially published wave.
A skipped body has unchanged inputs, so its previous summary and
explicit-free sites still describe the current wave. Reanalysis replaces
both its dependencies and sites. Inconclusive transfers withdraw old
evidence. Failure to converge in 64 waves publishes no sites.

The converged wave already used the final summaries. Reuse its projected
site sets instead of interpreting all bodies again. Diagnostic mode keeps
full sweeps and the tests compare these against dependency tracking.
This evidence expires at the end of the invocation. The earlier
reclamation graph precedes release insertion and cannot substitute for
this proof.

### Reclamation and loop proof boundaries · 27 December 2026

A registered declaration index owns the common callable-to-`DefId` map.
Each independent reclamation solve records only the specializations it
registers. The ordered reducer starts with the common IDs once when at
least one root exists, then adds the per-root entries. A specialization
keeps its generic declaration's ID. This relies on append-only registration
and on no solve reading the reducer's IDs. Revisit the split if either
condition changes. No identity survives a revision boundary by implication.

Permission to transfer a returned pointer is conditional on the producer
actually owning the active frame. LLVM checks the effective scope after
empty-frame elimination and iteration fallback. Inherited functions must
leave the caller's record chain untouched. Suspension barriers do not
own a frame either. A scoped producer still transfers its record before
teardown. This rule does not remove publication exports.

The loop fact layer now compares top-level counter assignment targets with
the guard's expected declaration using the current revision's expression
versions. A missing or mismatched target defeats the fact. Unresolved
writes also contribute defeat terms. This check covers the current
top-level increment recognizer. Extending it to other control flow requires
corresponding identity evidence. Transition analysis still uses names and
the check alone does not establish progress on every path.

### Call substitutions and transition identity · 28 December 2026

A parameter write in a direct callee belongs to that callee's parameter
list. During local effect collection the analyzer records distinct argument
storage lists for each resolved target. At the fixed point it translates
each parameter write through every list, including recursive permutations.
Parameter and global roots retain their declaration identity. Missing slots,
computed expressions and locals without a storage proof yield an unknown
write. An unknown write prevents precise argument preservation. Reads retain
their existing conservative provenance for LLVM attribute decisions.
This summarizes potential effects. It does not change parameter passing.

Each HIR reactor node carries its callable ID. Convergence joins on this
identity and the shape builder checks it before using the named transaction.
The AST and HIR progress scans preserve statement order and exclude direct
assignments after a local declaration of the same name, including the
individual names of destructuring declarations. Both require checked
constant subtraction before attributing a positive net step to a nested
addition and subtraction. The independent assignment-version check remains
in the fact layer. A candidate step alone does not establish termination,
absence of interference or permission to replace a reactive loop.

## Reactor progress and exit comparisons, 28 December 2026

The two transition graphs expose expression structure to a shared
counter analysis. A positive magnitude alone cannot distinguish addition
from subtraction. The analysis matches the update direction to a guard,
checks the original statement tree for competing direct writes and carries
the comparison's complement through `BoundedPre`, `LoopFact`, `Convergence`
and `ProgramConvergence.counter_exits`. Descriptor parity checks the exit
operator, counter and bound. In particular `i <= n` exits on `i > n`.
A bit-clearing step reduces the number of set bits. Its rank change
cannot stand in for an arithmetic unit step.

The standalone folded loop supplies its own strict comparison and unit
increment. An additional guard must be retained unless it follows from
the induction range. For example, with a nonnegative literal seed and
unit increments, `i < n` implies `n > 0`. Other guards go through the
reactor that evaluates the original predicate. Modulo dispatch has a
separate partition check. The shared HIR assignment walker also serves
web commits and enum representation analysis.

This is structural evidence. Shadowed names can conservatively block a
fold. The assignment walk alone establishes neither absence of indirect
writes nor full path coverage, arithmetic range safety or termination.
See the [integration plan](../plans/2026-12-28-085350-semantic-transparency-wave.md).

### Checked annotation sessions · 30 December 2026

The [checked constructor](../../src/hir/lower.rs) owns frontend rejection,
structural verification and typed verification on both routes. The optional
[typing session](incremental-compilation.md#session-boundary--30-december-2026)
can supply expression types for unchanged callables within that constructor.
The default CLI still annotates every callable. Cast resolution, ownership
analysis and proof checking receive no authority from a session hit.

### Body proof projections · 31 December 2026

Normalization preserves item order. The verifier carries the original
index into the projection callback and selects the corresponding checked
callable range. A parameter or local read must resolve to the declaration
at that occurrence. The field type and owner must agree with the source
slot. A forwarded read needs a unique direct DefId for the same owner
within this program. Scratch call and binding maps expire with the body.
Resolve entry occurrences separately in parameter scope before any
body locals exist. Replay supported getter comparisons against the
unchanged caller argument before substitution. A same-typed global
cannot supply that evidence. Watchdogs and unresolved entries still
block forwarding.

The structural verifier checks callable contract expression IDs in the
same set as body IDs, including during isolated specialization checks.
For scalar field proofs the compiler pairs the original AST and checked
HIR by declaration origin, contract role and child edge. Each field
requires a typed receiver bound to the parameter at that occurrence.
Preconditions, postconditions, watchdog conditions and fallback values
all participate. A missing witness discards the private copy. Apply
literal specialization only after these checks. The verifier still
consumes AST terms and never publishes a rewritten signature or summary.

For a scoped read the projection tracks active aliases by name and
checks the HIR key of every use against its let statement or pattern ID.
A new alias enters scope only after its initializer resolves to the same
field. Remove it when leaving the block or arm. Assignments and refutable bindings
cannot establish aliases. [Integer patterns](../plans/2027-01-01-110305-literal-patterns-and-page-cursors.md)
establish equality only on the matching arm. The compiler checks
the pattern literal's HIR type and value separately from the receiver
witness on the scrutinee. [Range projection](../plans/2027-01-01-120814-range-proofs-and-read-costs.md)
requires separate witnesses for both endpoints. Statement and expression
matches annotate and check pattern expressions in the enclosing environment
before introducing arm bindings. A scalar parameter used as a bound must
resolve to the same checked parameter ID at every use. The private projection
keeps those parameters in their original positions and replaces only the
first, single-field receiver. A change to either
value, either type or the inclusion of the upper bound prevents the
rewrite. This limited proof does not authorize
substitution across mutable generations. See [scope evidence](../plans/2027-01-01-031534-field-misses-retries-contract-scopes.md).
For [ordered guarded reads](../plans/2027-01-01-090616-guarded-arms-and-presence.md)
the guard and result share one checked pattern identity. A sibling can
reuse the spelling but cannot supply that witness. The private Boolean
term preserves the first matching arm and requires a total fallback.
[Compound guard checks](../plans/2027-01-01-101534-compound-guards-and-sparse-fields.md) follow
the original HIR child edges under negation, conjunction and disjunction.
Every use needs a witness even in a branch that short-circuits.
See the [admission matrix](verifier-arithmetic.md#body-proof-evidence-and-checked-projections).
