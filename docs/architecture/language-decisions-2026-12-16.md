# Briev language decisions for the open-issue roadmap

Recorded 2026-12-16 in Europe/Amsterdam. These decisions guide implementation
of [the open-issue roadmap](../plans/2026-12-16-093604-open-issue-roadmap.md).
The [execution plan](../plans/2026-12-16-093816-open-issue-execution.md) tracks
the evidence required for delivery.

## Reactive joins and phase progression

Use `sync<group>` to join the members of a group that fired in the same
reactor step. Their writes become visible together. A regular `publish` node
can become eligible at the next guard sample and advance an ordinary phase
variable. A guard such as `[leftDone && rightDone]` describes what publication
requires. A group can finish after only one eligible member runs, so a group
commit alone does not establish both completion flags. Design the guards and
updates so completion facts describe the current stage.

The phase protocol uses existing nodes, guards, state and `sync<group>`.
Native ordered dispatch for sync groups is tracked by
[#273](https://github.com/Randozart/briev-lang/issues/273). Preserve the
concurrency classification and write-overlap checks when extending the native
path. See [concurrency and modifiers](concurrency-and-modifiers.md#syncgroup--the-group-barrier).

## Function results and effects

A `defn` may omit its contract and its result annotation. A value tail or
a value-bearing `term` contributes to result inference. Both of these infer
`Int`:

```briev
defn double(x: Int) { x * 2 }
defn doubleEarly(x: Int) { term x * 2; }
```

A body with no value site has result `Void`. A bare `term;` exits early from
that body. Falling through also completes it.

```briev
defn finishEarly() { term; }
defn finish() {}
```

An explicit `-> Void` rejects a value-producing tail. Value returns must
agree with the function's result type. A tail expression has no final
semicolon. A block declaration can use its optional trailing semicolon.

The result type describes returned values. Effect rules apply independently.
A `defn` cannot mutate state outside the call. Audit the existing rules for
mutable inputs, distinguishing updates to local values from writes visible
through a caller alias. Use a `txn` or the owning node for caller-visible
slice writes in design examples.

An unresolved value result is an inference gap. In particular, the legacy
disagreement between an `Int` at a call site and a `void` backend signature
does not define the language. See the [implementation reference](agent-reference.md#arrowless-output-inference-2026-10-16-term-semantics-plan-step-6).

## Integer-bound iteration

The proposed shorthand `foreach i in dst.Count#()` iterates indices from
zero up to, excluding, the bound. Evaluate the bound once and derive the
same proof facts and empty-range behavior as `0..bound`. Existing iterable
loops continue to yield elements. The compiler must lower the integer form
consistently before it is documented as supported. See the
[iterable protocol](iterable-protocol.md).

## Slices, layout and memory access

Build the proposed borrowed slice surface from existing `&value`, indexing
and generic syntax. Carry bounds, provenance, lifetime and a read or write
footprint through calls. Adjacent writable slices require a disjointness
proof. A physical guarantee must come from the applicable strategy, metadata
or ABI contract. Values of the same type can have different representations,
and storage can disappear when no observation or constraint requires it.
Frame accessors report the properties they expose. See
[SPEC §2.1](../../spec/SPEC.md#21-types-have-no-canonical-layout).

Use ordinary typed reads and assignments for Briev values. Use `Load#` and
`Store#` where an address and access width are part of the operation. Derive
efficient typed lowering and optimize raw operations from alias, memory
effect and width proofs. Keep the existing atomic intrinsic names and
ordering vocabulary. Existing `exact defn` and `approx defn` express
floating-point treatment. The guarantee in
[#285](https://github.com/Randozart/briev-lang/issues/285) needs validation
through the final native link.

## Software hold laws

In the assignment form `hold doorOpen = true { indicator = true; }`, establish
`indicator = true` when the guard becomes true, before that active state
becomes observable, and preserve it while the guard remains true. Reject a
contradictory write if its path can overlap the active guard. A write on a
provably exclusive path may set another value. The assignment form describes
both establishment and preservation. See
[SPEC §9.4.2](../../spec/SPEC.md#942-static-hold-laws) for implementation status.

## RBV, GPU and tooling

The RBV publishing design uses an optional authored `<head>`, build-time
`b-markdown`, and opt-in static output. See the
[RBV publishing plan](../plans/2026-12-15-231249-rbv-document-publishing.md).
Use existing import and component mechanisms as the starting point for
shared RBV components. The browser playground needs its own qualified
execution boundary; see
[Learn Briev browser playground](features/learn-briev-playground.md).

Prepared GPU execution should reuse the existing session shape. Verify
resident buffers and transfer counts before extending the API or documenting
a performance claim. Tooling proposals should fit the existing CLI and
test-runner surfaces. Neither track requires a new language keyword.

## Variable work sets and worker affinity

A proposed data-parallel extension should describe a runtime-sized set of
logical work items. A range or iterable supplies the candidates. A stride
changes which indices are visited, and a predicate selects which candidates
run. The compiler and runtime choose how to partition the selected work
over available workers. Existing `on thread <N>` continues to mean affinity
to one physical reactor worker. Introduce a separate worker-limit surface
only if a real resource budget requires it.

An explicitly concurrent work set must carry proofs for the writes of the
selected items. Reads shared across items are compatible. Strided writes
need a disjointness proof, and a guard can establish that only one item
writes each location. A filter that reads mutable state also needs a
defined sampling point and protection from conflicting writes.

### Strided traversal

Use the existing slice form `values[start:end:stride]` as the iteration
domain. The stride selects elements. The compiler chooses how to partition
them across workers. The proposed concurrent form binds the element:

```briev
async foreach value in values[start:end:stride] {
    consume(value);
}
```

In this example, `consume` stands for an operation whose effects allow
concurrent calls. How to bind an original index or a writable element
reference remains open. The slice syntax does not promise a particular
storage representation.

### Completion and observation

The closing brace of the proposed `async foreach` joins the iterations
that ran. The next statement can observe all their completed writes. An
empty work set completes immediately. The compiler may elide physical
synchronization when it can prove equivalent observable behavior.
Printing, sending, or otherwise exposing results uses ordinary Briev
operations. A function named `publish` is an ordinary callable.

Reactive nodes use the existing `sync<group>` join. The fired members'
writes become visible together. A separate node can observe them at the
next eligibility sample. It uses a guard such as `[leftDone && rightDone]`
if it needs both results. The group can complete after just one member
runs, so the guard remains responsible for that stronger requirement.

First evaluate this design against the disjoint-range work in #262 and
the local-affine and guarded-writer tests in #272. Cover empty sets,
strides that leave a tail, overlapping writes and a filter whose inputs
can change during execution. Compare serial, one-worker and many-worker
outputs. Scheduling policy, mutable filter sampling, and early exits from
a concurrent loop still need specification. The `async foreach` example
above illustrates the proposed behavior.

## Derived inlining for leaf accessors

For #277, the default optimizer should decide whether a call is inlined.
A programmer writes the accessor and its contracts. The compiler derives
the relevant ownership, effects, and code-size tradeoffs. If an accessor
is unexpectedly expensive, explain which fact or optimization was missing.

The linked reproducer showed that reclamation treated `PtrAdd#` as a
fresh allocation. The resulting ownership frame forced a small accessor
out of line. Pointer arithmetic derives an address from its base, and the
derived value retains that base's lifetime and escape obligations. Fix
the ownership model before changing inlining policy. A real region or
observable effect still constrains the optimizer.

The first delivery for #277 is a proof-based default and a matched
linked-code comparison. An explicit `inline` spelling remains a proposal.

The pointer-provenance correction landed in `b5ce7a663`. With the native
LTO link, the downstream decoder fixtures `a3r_decode`, `q12_decode2`,
and `q13_e2e` have no calls to `ld1` or `ld2` in the executable. The
`q13_e2e` oracle reproduced the expected token sequence. Measurements
on that workload require a matched baseline and are still outstanding.
See the [downstream qualification record](../plans/2026-12-16-175604-qualify-derived-inlining-on-inference.md).

## Explicit script boundary and formatted output

For #292, an optional file-scope `beginprogram;` marks the first point
of a one-shot script. Code before the marker consists of genuine module
declarations. Executable statements and script-local bindings follow it.
The existing implicit flat-script form and the reactive `[beginprogram]`
guard keep their current meanings. The explicit boundary is planned.

For #293, formatted `print!` and `println!` evaluate the supplied
arguments once, from left to right, before writing the outer format.
Positional and repeated placeholders use the captured values. A print
inside an argument retains its observable output and occurs before the
outer print. If an argument exits the program, the outer print has yet
to start. This ordering is the decided behavior and still needs compiler
and interpreter coverage. See the [implementation plan](../plans/2026-12-16-121744-script-entry-and-print-decisions.md).
