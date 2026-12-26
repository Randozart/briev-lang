# Semantic transparency in Briev

Design agreed on 26 December 2026. The [language specification](../../spec/SPEC.md) defines conformance. This document explains the complete design, including the open question of environmental substitution. **Staged** examples describe the language target. Staging covers the new descriptors, compile-time forms and lifetime rules throughout this document. It does not imply that today's compiler accepts the example.

A library author can write a sum without choosing an allocator, a stack layout or a parallel execution strategy.

```briev
defn sum(values: Slice<Int>) -> Int {
    let total = 0;
    foreach i in values.Count#() {
        total += values[i];
    }
    total
}
```

An audio engine that calls this library might need stronger guarantees. In the staged design it can state them where the requirements arise.

```briev
check !sum::Allocates;
check !sum::Blocks;
check !sum::IO;
check sum::StackBytes <= 256;
```

The author of the sum need never have anticipated the audio engine. The compiler must show why each requirement holds for the selected implementation, or identify the unmet obligation. A check cannot make the property true by asserting it.

## 1. What the programmer controls

* **Semantic transparency.** Expose relevant facts through descriptors, diagnostics or explanations. Preserve what justifies each fact.
* **Intent.** A declaration can restrict behavior, bind an interface or pin a property. A redundant declaration grants no extra optimization rights.
* **Derivation.** Infer everything the visible program establishes. The ordinary program gets the same opportunities as one with redundant annotations.
* **Ambiguity.** Ask when observable intent is missing. For example, an opaque queue may retain a pointer. A choice between two equivalent representations stays with the compiler.
* **Verification.** Check visible implementations against their promises. Identify trusted external assumptions and their dependencies.
* **Physical transparency.** Report the representation actually chosen. A query alone never requests storage for a value that disappeared.
* **Optimization.** Every useful proof should reach a named consumer or have a recorded reason why there is no runtime consumer. Preserve the source guard that conveys the programmer's intent.

## 2. Contracts without filler

| Form | Caller or enabling condition | Guarantee or transition goal |
|---|---|---|
| Omitted on a `defn` | Implicit | Implicit |
| `[p]` or `[p]]` | `p` | Implicit |
| `[[q]` | Implicit | `q` |
| `[p][q]` | `p` | `q` |
| `[!/x]` | `!x` | `x` |
| `[!/!x]` | `x` | `!x` |

```briev
defn double(x: Int) { x * 2 }

defn square(x: Int) -> Int
    [x >= 0 && x <= 1000][term == x * x] {
    x * x
}
```

The inferred result comes from value sites. A function without a value site returns Void. A tail expression has no semicolon. A precondition constrains callers. A result postcondition describes a successful return. A node's goal and convergence obligations keep their reactor semantics.

Staged shorthand for ordinary functions follows the original design.

```briev
defn identity(x: Int) -> Int [[term == x] { x }

defn positive(x: Int) -> Int [x > 0]] { x }
```

At the 26 December baseline, the debug compiler accepted `[x > 0]` and `[true][term == x]` on an identity function and rejected both asymmetric forms. The [parser](../../src/parser/definitions.rs) has separate paths. The [proof engine](../../src/proof_engine/mod.rs) already suggests the shorthand. Until support agrees, use the accepted forms in runnable lessons. Do not lose the distinction between omission and written truth during formatting, proof or caching. A bracket inside a nested expression must retain its own meaning.

## 3. The current frame

In the staged design `values::Bytes` queries a value, `sum::Allocates` queries a callable and `::Allocates` queries the enclosing callable. Ordinary loops and branches retain that frame. A nested callable has its own frame. An unqualified property without a suitable frame is an error. There is no need to bind a variable called `self` or treat `_` specially.

```briev
defn identity(x: Int) -> Int
    [[term == x && !::Allocates && !::Blocks] {
    x
}

check !identity::Allocates;
```

An interface guarantee travels with the definition. An external check expresses a consumer's requirement. Inside the body, `check !::Blocks;` still queries the whole callable. It cannot certify only the prefix preceding the check.

## 4. Two views of allocation

Consider a logical operation that constructs a growable owned collection, inserts known elements and returns their sum. Its semantic allocation effect can be true even when the optimizer replaces the entire computation with a constant. Conversely, lowering a logically allocation-free operation may introduce a temporary heap buffer. Both differences matter.

| Program or lowering | `::Effects.Allocation` | `::Allocates` |
|---|---|---|
| Logical allocation remains on the heap | True | True |
| Owned intermediate eliminated | True | False |
| Lowering introduces a heap temporary | False | True |
| Scalar calculation requiring neither | False | False |

Each row assumes the relevant facts have been established. A fixed array declaration alone does not establish a logical dynamic allocation. A missing allocation record proves nothing.

```briev
check !decode::Effects.Allocation;
check !decode::Allocates;
```

The first protects the logical algorithm across implementations. The second protects the consumer against physical allocation in the selected build, including generated helpers. They may be requested independently.

The compiler first establishes logical facts, collects requirements and selects a legal implementation. It freezes the decisions a physical query inspects, evaluates the query and verifies the obligation against final lowering. A specialization that changes a dependency needs new evidence. Cyclic evidence cannot discharge a check. A target that cannot establish a required bound must explain what remains unknown.

## 5. Ownership at the boundary

[Ownership algebra](../../spec/SPEC.md#141-universal-ownership-algebra) already gives us the words. Visible Briev bodies should usually need none of them.

```briev
frgn inspect(borrow data: Ptr<Byte>) from #System;
frgn submit(consume data: Ptr<Byte>) from #System;
frgn allocate(size: Int) -> owned Ptr<Byte> from #System;
frgn view(borrow source: Buffer) -> borrowed<source> Slice<Byte> from #System;
```

The first call permits use during the call. The second transfers ownership. The third gives ownership to the caller. The fourth returns a view limited by its source. Shared ownership additionally requires a declared retain and release policy. Borrowing alone establishes neither immutability nor disjointness. Foreign promises enter the trust ledger.

For a staged Briev example, a view may depend on its input.

```briev
defn firstHalf(borrow values: Slice<Int>)
    -> borrowed<values> Slice<Int> {
    values[:values.Count#() / 2]
}
```

Releasing the backing owner and then reading the view is invalid. The diagnostic should trace the source through the return, release and later access. `free` asks for a legal release point. `keep` transfers lifetime responsibility. Ordinary last use needs neither. At managed shutdown, proven private storage must be reclaimed when its lifetime reaches exit.

Staged descriptors include `::Owner`, `::Ownership`, `::Lifetime`, `::Borrowed`, `::Shared` and `::Escapes`. An owner identity can survive storage elimination. Equality of owners alone never proves that two views have compatible permissions or lifetimes.

## 6. Regions and access sets

A logical region names a root and a set of accesses. Two slices of the same array may be disjoint even when their enclosing address intervals overlap, as happens with even and odd elements. Proofs must account for empty slices, stride, bounds, overflow, element widths and the provenance of the root.

Staged spellings for a staged relationship follow.

```briev
defn copy(src: Slice<Int>, dst: Slice<Int>)
    [src.Disjoint#(dst) && dst.Count#() >= src.Count#()] {
    foreach i in src.Count#() {
        dst[i] = src[i];
    }
}
```

For an array of 256 elements, `copy(values[:128], values[128:256])` satisfies the region requirement. `copy(values[:128], values[64:192])` violates it. For an operation without that requirement, preserve legal overlapping behavior whenever independence is unknown. A predicate is a proof obligation, never an unchecked alias promise.

Staged queries include `a.Overlaps#(b)`, `a.Within#(b)`, `a::Region.Disjoint#(b::Region)` and `a::Initialized`. Prefer library operations over additional intrinsics wherever the underlying facts suffice. A region query never forces a stable address.

## 7. Effects through a call chain

```briev
txn update()[ready][done && !::Blocks] {
    counter += 1;
    done = true;
}

check !update::IO;
```

A write to a counter also reads its prior value here. Adding logging to a helper can invalidate the external I/O check. A path that blocks forever violates the blocking guarantee even though no result is returned. Include early exits, indirect calls, cleanup and callbacks in the analysis.

The staged expression `[[data.Count#() > 64 || !::Allocates]` guarantees allocation freedom for lengths through 64 inclusive. Above that bound it grants no guarantee. The compiler must preserve which input the length describes and the path conditions under which an effect is reachable.

Staged set operations make the same information available to consumers.

```briev
check update::Writes.Contains#(counter);
check update::Writes.Subset#([counter, done]);
check left::Writes.Disjoint#(right::Reads);
check right::Writes.Disjoint#(left::Reads);
check left::Writes.Disjoint#(right::Writes);
```

Set members denote bindings or regions, never the current integer values. A shadowing declaration creates a distinct member. These checks cover conflicts. They do not request concurrent execution or replace explicit reactor classification.

## 8. Compile-time programming

Use the existing `$const`, `$let`, `$defn`, `$txn` and expansion mechanisms to compute with descriptors. Compile-time bindings disappear from the executable. This staged example assumes a contiguous buffer of fixed-width elements with no padding between elements, a nonzero element size and frozen sizes.

```briev
$const BufferBytes = buffer::Bytes;
$const ElementBytes = element::Bytes;
$const Capacity = BufferBytes / ElementBytes;
```

Physical size alone cannot recover the logical count of an arbitrary collection. Use its count operation for that question.

### Conditional checks and maintained invariants

These forms are staged. A conditional check applies in the selected compile-time branch.

```briev
$when embedded {
    check controller::StackBytes <= 512;
}
```

`$hold` maintains a requirement across relevant specializations and later lowering decisions.

```briev
$hold realtime {
    check !update::Allocates;
    check !update::Blocks;
    check !update::IO;
}

$hold accelerated {
    check kernel::DeviceEligible;
}
```

For example, a device specialization may introduce a host transfer after initial analysis. Evidence about an earlier candidate cannot certify the final one. A `$when` selects a block at evaluation time. A `$hold` registers a law for every applicable specialization and its final implementation. Device eligibility itself requires a named target and proven capabilities. Neither form authorizes inventing an effect-free body. Ordinary assignment-form `hold` still establishes and maintains a value when its guard becomes active.

### Inspecting an interface

Staged iteration over typed operation descriptors could let a driver author check every handler at once.

```briev
$const handlers = InterruptHandlers::Ops;

$foreach handler in handlers {
    check !handler::Allocates;
    check !handler::Blocks;
    check handler::StackBytes <= 256;
}
```

A verification report should name the operations covered. A test expecting handlers should also establish that it found some. Adding an operation changes the dependency set, even if all existing bodies are untouched.

### Evaluation discipline

Track the source, compiler configuration, target facts and permitted external inputs each evaluation reads. Record unsuccessful lookups. A formerly absent file appearing can change import resolution. Replaying a cached result requires the same relevant inputs and permissions. Isolate undeclared environmental effects. Budget exhaustion or failure to converge should name the expression, evaluation chain and limit. Neither outcome supplies a value or a proof.

## 9. Environmental dependencies

A caller can pass a clock satisfying a trait. A statically known provider can specialize the implementation, provided resolution and observed effects are preserved.

```briev
txn update(clock: Clock)[ready][done] {
    currentTime = clock.now();
    done = true;
}
```

In this sketch the application supplies a system clock and a test supplies a simulated clock. The same arrangement applies to a memory filesystem, seeded randomness, recorded network responses and a reference accelerator. The provider must satisfy the required interface, including its effects.

The open issue is composition through many layers. Can an application select a provider once through ordinary imports or bindings and substitute it in tests without editing a dependency? Prefer those mechanisms and trait specialization before introducing service syntax. Resolution must disclose which provider supplied each fact. No function named `main` gains special status.

## 10. Task lifetime and cancellation

```briev
{
    let left = spawn workLeft();
    let right = spawn workRight();
    let a = await left;
    let b = await right;
    combine(a, b);
}
```

The lifetime proof tracks captures, captures reachable through aliases, both linear handles, suspended work and cleanup. Where all uses finish before exit, task state may fit in local storage. A lexical block alone does not establish that proof.

Two additional behaviors are **staged**.

```briev
let task = spawn calculate(values);
defer free task;
when ready {
    let result = await task;
    use(result);
}
```

Under conditional cleanup, the successful consuming await discharges the pending obligation. On the other path cleanup would still be due. Every continuing path must have exactly the right owner. The design must distinguish a pending obligation from an ordinary second consumption.

```briev
scope {
    let left = spawn workLeft();
    let right = spawn workRight();
    let result = await left;
    term result;
}
```

Under explicit scoped cancellation, an early return requests cancellation of the unfinished child and wait for cleanup before releasing captured storage. A blocked child must reach cancellation or completion. A foreign call cannot be interrupted mid-call. A parent cannot complete while cleanup is outstanding. Cancellation can suppress observable work. Ordinary block exit does not silently acquire this behavior.

Reactor `async` and `sync<group>` still classify firings, `on thread` still controls placement, and task operations still govern handles. Independence does not implicitly opt nodes into concurrency. There is no additional phase or privileged publish operation.

## 11. Asking the compiler for evidence

The proposed `brievc explain program.bv` interface should project the decisions that actually governed compilation. Suggested filters are `--ownership`, `--effects`, `--proofs`, `--allocation`, `--parallelism`, `--layout` and `--optimization`. A structured JSON view would serve editors and automated regression tests. This is a tooling design, not an available command.

An illustrative successful explanation might read as follows.

```text
decode
  input         borrowed, never retained
  result        owned, built in caller destination
  allocation    logical yes, physical no
  input bounds  established by caller contract
  independence  established by slice bounds and root identity
  lowering      temporary eliminated, bulk transfer eligible
```

A refusal is often more useful.

```text
transform
  Iteration i writes values[i + 1].
  Iteration i + 1 reads that element.
  Reordering may change the result.
```

```text
encode → submit → foreign_queue
  The foreign queue may keep the pointer after the call.
  Declare borrow for call-only use or consume for transfer.
  If ownership is shared, describe the retention policy.
```

An explanation should identify the target, specialization, relevant locations, evidence, remaining uncertainty and the decision made. Eligibility and actual selection are distinct.

## 12. Evidence and proof provenance

| Record | What a consumer may conclude |
|---|---|
| Declared | Someone requires the property. Its discharge is still needed. |
| Proven | The derivation holds under its recorded premises. |
| Assumed | A named trust boundary supplies the premise. Preserve that dependency. |
| Refuted | An established contradiction rules it out. |
| Unknown | Evidence is insufficient. No optimization may depend on its truth. |
| Conditional | The fact applies only where the recorded condition holds. |

These dimensions can coexist. A conditional guarantee may be proven using a foreign assumption. A caller relying on it must establish the condition and retain the assumption. A recursive cycle of declarations alone proves nothing.

For two adjacent slices, record the root identity, extent, half-open endpoints, value versions and absence of intervening changes. If a later binding shadows that root, the old fact cannot describe the new one. If a callee can mutate a bound, the proof must survive that mutation before reuse.

## 13. HIR as the semantic authority

The parser records syntax and provenance. Resolution and typed HIR establish identities, types, capabilities, value versions and control flow. Shared analyses derive contracts, effects, ownership, regions, initialization, concurrency, progress and representation requirements. Reflection, diagnostics, interface summaries and lowering consume that evidence.

A loop illustrates why the copies of a fact matter. Suppose a variable starts at zero and the loop tests it before assigning one. On the second iteration the first test can see one. Using the entry value for every visit can erase a reachable branch. Establish carried versions at the loop header, account for zero trips at exit and preserve unaffected facts. The same discipline applies to branches, calls and task suspension.

Once the target chooses representations, track emitted properties with each value. Verify widths, lifetimes, resource requirements and generated operations through final lowering. The interpreter remains the semantic reference. The [proof inventory](proof-efficiency-inventory.md) records the current engineering context.

## 14. Separate compilation and verified summaries

An interface summary for the bounded square above can record the input range, result equation, absence of external effects, parameter ownership and arithmetic policy. A caller that relies only on the result equation can reuse that proof when the implementation changes and the equation is re-established. A caller containing inlined code also depends on the body.

| Change | What to revisit |
|---|---|
| Comment or location edit | Source maps, diagnostics and expansions that read locations |
| Body edit | Implementation, summaries and dependent generated artifacts |
| Ownership, effect or contract change | Callers relying on the changed facts |
| New operation or formerly absent import | Enumeration, resolution and their dependents |
| Target, ABI, tool or policy change | Dependent physical decisions, proofs and generated code |
| Compile-time input change | Dependent evaluations and expansions |

Potential reuse boundaries include parsed modules, resolved and typed HIR, effect and ownership summaries, proofs, compile-time results, lowering decisions and target artifacts. Validate dependencies at each layer. Compare warm results against a cold build after both relevant and irrelevant edits. See [incremental compilation](incremental-compilation.md).

## 15. What constitutes verification

Generate inputs within contracts, preserve replay seeds and shrink failures without discarding the condition under test. For a state model, distinguish a proof from a bounded exploration, sampling, a violation with a witness and an unknown result. A short passing run does not establish an unbounded guarantee.

Virtual time allows a test to advance the clock over missed releases and check coalescing, deadline and cancellation behavior without waiting on the host. The [SimClock tests](../../tests/simclock_model.rs) exercise a scheduling model. They do not establish live scheduler timing. Test actual targets separately.

For every new gate, force the violation it claims to catch and check that it fails for the intended reason. Require a positive floor on the work inspected. An empty set of handlers can otherwise make every handler look safe.

## 16. Where proofs can improve generated code

| Evidence | Possible use | Remaining constraint |
|---|---|---|
| No escape, bounded lifetime | Scalar replacement, stack or task-local placement | Address identity, alignment and stack budget |
| Last use and no retained aliases | Early release and storage reuse | Cleanup order and all exits |
| Known destination | Direct result construction | Caller ABI and overlap |
| Disjoint regions | Bulk transfer, vectorization, fewer reloads | Order, widths and observable accesses |
| Proven bounds and initialization | Remove redundant checks and fills | All paths and written extents |
| Stable inputs | Hoist computation | No newly executed trap, blocking or effect |
| Unused pure result | Eliminate call | Termination and possible failure |
| Independent iterations | Parallel or vector lowering | Explicit scheduling and order requirements |
| Arithmetic ranges | Narrow operations | Overflow, sign and conversion semantics |
| Exact reassociation | Change reduction order | Floating-point semantics and explicit strategies |
| Proven branch predicate | Eliminate redundant branch | Validity at that exact value version |

These are possible consumers, never benchmark-specific rules or measured speed claims. Compare observable results before drawing conclusions from linked artifacts and timings.

## 17. Status and remaining language choices

**Existing foundations** include contracts, ordinary assignment, lifetime operations, lexical tasks with linear handles, explicit reactor classification, compile-time bindings, frame accessors and partial foreign ownership checking.

**Staged commitments** include consistent one-sided contracts, current-frame reflection, separate semantic and physical queries, effect obligations through both contracts and checks, transparent ownership and access relationships, evidence-backed explanations and reusable summaries. Consult the SPEC for the boundary between required behavior and exploratory syntax.

**Open language question.** How should an importer supply an environmental provider across a dependency graph? Both region predicate spellings denote the same relationship. `::StackBytes` and `::HeapBytes` expose proven upper bounds for the selected implementation. Unknown resource bounds cannot certify a numerical limit under any spelling.

## 18. Sources and design lineage

[Blood](blood-provenance.md) inspired the comparison of boundary ownership, service substitution, scoped task guarantees, bounded evaluation, verification and virtual time. Briev keeps its own contracts, reactor, inference and layout independence. [Rattle, Goose, Vx and Plush](optimization-prior-art.md) informed the work on independent verification, proof consumers, transfer reasoning and representation choices. These links preserve source pins and distinguish adopted work from research. The language decisions recorded here supersede older design advice wherever they conflict. Dated experiments retain their original meaning.
