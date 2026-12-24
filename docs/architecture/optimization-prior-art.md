# Optimization ideas from Rattle, Goose, Vx and Plush

Research reviewed 2026-12-21 against Briev `599f052a7`. These are design proposals.
The [concurrent plan](../plans/2026-12-21-114610-checked-optimization-workstreams.md) assigns the first experiments.

**No new syntax is proposed.** Briev can choose storage, move work or eliminate it
when the result preserves observable behavior and every explicit constraint.
[The layout rule](../../spec/SPEC.md#21-types-have-no-canonical-layout) applies
even to two values with the same type. A strategy, ABI boundary, frame observation,
synchronization point or observable failure can limit that freedom.

## Attribution and scope

Credit goes to Anthropic's **Rattle** team, the **Goose** project, the **Vx**
project and Maxime Chevalier-Boisvert and the **Plush** contributors.
[Goose's authorship statement](https://github.com/aardappel/goose/blob/a051413df07af42c1bcfb1fa2c75883c438b0c7f/README.md#authors)
credits Wouter van Oortmerssen with language and compiler design and Claude
Fable with compiler implementation, benchmarking, samples and documentation.
The links below pin the sources inspected, including the particular
Vx and Goose projects selected. The proposed Briev adaptations are our own.
No upstream code or dependencies are incorporated. Retain the relevant credit
in future design records and review the exact license and notice obligations
before reusing any code.

The review followed compiler sources into checkers, lowering and regression
fixtures. It did not run the upstream suites or reproduce their performance
claims. An upstream mechanism earns a Briev experiment only when we can name
a missed optimization or a correctness gap and a test that could disprove it.

## Rattle — check what a pass claims

Rattle's [verification boundary](https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/README.md) starts at MIR and trusts
source lowering. Its [register liveness checker](https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/compiler/backend/codegen/optimizing/ir/mid_flow/src/live_check.rt#L55-L78)
checks entry reachability, successor closure and reads before writes against
computed live sets. A conservative superset can be safe yet costly.

Apply that separation to [Briev callable liveness](../../src/hir/defn_liveness.rs).
The domain changes from registers to callables. Independently enumerate observable
roots and validate that each required outgoing edge reaches a retained callable.
Include contracts, exports, callbacks and generated helpers. Reusing the producer's
edge list as the entire oracle could hide an omitted edge in both places.
Remove one required callee to test rejection. Count conservative keep-all decisions
separately so retaining everything cannot masquerade as effective pruning.

Extend the same discipline to [checked cast routes](backend-contracts.md#2026-12-21--checked-cast-routes).
Bind facts to the revision, target and actual value. A changed specialization,
binding or conversion invalidates dependent decisions before proof or emission.
Record which consumer used each fact and which paths still fall back. These
checks cover specific invariants. They leave source lowering, unchecked consumers
and the final machine code as separate verification obligations.

## Goose — track the value that earned the proof

### Bounds and capacity

Goose's [bounds analysis](https://github.com/aardappel/goose/blob/a051413df07af42c1bcfb1fa2c75883c438b0c7f/src/bce.h#L8-L26) uses difference constraints
and versions of variables and lengths. A loop that captures length 10 can still
read indices 0 through 9 after growth to 12, provided the same collection
remains accessible and the index stays in range. Shrinking to 8 invalidates
that argument. Even growth can invalidate a borrowed data pointer.
A proof of valid indices says nothing about space for the next append.

Briev already tracks collection lengths. The [AST analysis](../../src/analysis/coll_length.rs)
and [HIR analysis](../../src/hir/coll_length.rs) veto a whole state collection type
when one sibling is unproved. The [emitter](../../src/backend/llvm/emit_expr.rs)
looks up the transaction and base type. Local pre-growth already distinguishes
receiver names. Preserve the veto until the consumer can use a stable binding,
receiver version and operation identity. Two queues of one type should then
retain different guards when only one can fill.

Start with existing facts. Add relational reasoning only for measured misses.
Use target-specific limits and account for wrapping, aliases, calls, suspension
and branch joins. Follow Goose's [keep and elide tests](https://github.com/aardappel/goose/blob/a051413df07af42c1bcfb1fa2c75883c438b0c7f/test/optimizer/bce.goose)
and [argument snapshot case](https://github.com/aardappel/goose/blob/a051413df07af42c1bcfb1fa2c75883c438b0c7f/test/optimizer/bce_argument_lengths.goose).
Check both the decision and the executable result.

### Allocation lifetimes

Goose [accounts for data stacks per program and worker](https://github.com/aardappel/goose/blob/a051413df07af42c1bcfb1fa2c75883c438b0c7f/src/codegen_stacks.h).
Briev can use [reclamation facts](../../src/hir/reclamation.rs) to compare
elimination, reuse of disjoint slots, shared regions and separate allocation.
Keep the choice local to a value. Include alignment, escaping addresses, alias
lifetimes, worker overlap, early returns and retained memory at peak load.
An escaping reference or a concurrent reader can extend a lifetime past its
last lexical use. Retain the existing safe allocation when evidence is incomplete.

### Recursion and loop lowering

Goose's [base-case inliner](https://github.com/aardappel/goose/blob/a051413df07af42c1bcfb1fa2c75883c438b0c7f/src/optimize_basecase.h) can avoid leaf frames
in a branching recursive walk. Bind arguments once in source order. A repeated
predicate must be pure, stable and safe to evaluate again. Its
[alias regression](https://github.com/aardappel/goose/blob/a051413df07af42c1bcfb1fa2c75883c438b0c7f/test/optimizer/basecase_aliased_guards.goose) illustrates
why a preceding write can change the answer. Preserve Briev's contract checks
and error order. Compare a branching tree with a linear recursion control and
charge code growth against the saved calls.

Goose's [loop shaping](https://github.com/aardappel/goose/blob/a051413df07af42c1bcfb1fa2c75883c438b0c7f/src/optimize_loops.h#L1-L27) suggests three later
experiments. Block a nonnegative loop by a constant modulus, normalize a proven
non-wrapping countdown, or compute independent floating-point terms in parallel
and accumulate them in original order. Check tails, zero iterations, rounding,
traps and observable effects. A preserved addition order alone cannot justify
moving a failing term. Inspect optimized output first to see what LLVM already does.

## Vx — separate transfer legality from transfer cost

Vx [checks transfer paths and estimates cost](https://github.com/vx-lang/Vx/blob/3725ad51258c3a3a931e06c53214f3b71f5b2b7d/src/hir/check/transfer.rs#L1924-L1935).
Its [W1041 analysis](https://github.com/vx-lang/Vx/blob/3725ad51258c3a3a931e06c53214f3b71f5b2b7d/src/hir/check/repeated_transfers.rs) warns about repeated
host-loop transfers. The [positive and negative cases](https://github.com/vx-lang/Vx/blob/3725ad51258c3a3a931e06c53214f3b71f5b2b7d/tests/backend/pass/a_transfer_in_a_loop_that_copies_the_same_values.vx)
and [GPU-loop exclusion](https://github.com/vx-lang/Vx/blob/3725ad51258c3a3a931e06c53214f3b71f5b2b7d/tests/warnings/pass/w1041_not_for_a_loop_in_a_gpu_region.vx)
show why apparently identical copies deserve scrutiny. Automatic elimination
is a proposed Briev extension.

Briev's [resident verdict](../../src/analysis/accel.rs) can force full copies
throughout a program when the host touches one kernel array. That protects
against copying stale staging data over newer device results. Preserve it until
each buffer has a known current version, authoritative location, alias set and
completion dependency. A fallback must reconcile newer versions before packing
or unpacking. A host read must see the latest completed write.

Use target metadata for legal routes, then compare bytes, bandwidth, launch
latency and waits. Keep ordinary accessors and explicit concurrency semantics.
For example, an immutable input might upload once, device intermediates might
stay resident and a small output might return each iteration. Derive this from
effects alone. Check host writes, zero-trip loops, partial updates, concurrent
users and failure paths before suppressing any transfer.

## Plush — resolve once when identity is stable

Plush's [field cache](https://github.com/maximecb/plush/blob/525f9b0fe216005056da5532a8c6ceea2210bfb3/src/vm.rs#L2515-L2534) guards a slot by object identity
information and falls back on a miss. Its [cache tests](https://github.com/maximecb/plush/blob/525f9b0fe216005056da5532a8c6ceea2210bfb3/tests/inline_caches.psh)
exercise changing receivers and callees. Its [code generator](https://github.com/maximecb/plush/blob/525f9b0fe216005056da5532a8c6ceea2210bfb3/src/codegen.rs#L87-L127)
also reuses temporary registers within a function.

Briev's [interpreter](../../src/interpreter/eval.rs) searches field names in
`product_field_index`. Profile repeated lookups first. Prefer a resolved logical
field ID for a known schema. For genuinely dynamic fields or calls, compare a
guarded per-site cache against ordinary lookup. Guard the actual schema or
callable revision, preserve closure captures and fall back on any mismatch.
A logical field ID cannot prescribe a physical byte offset. Keep an uncached
reference path for differential tests.

Measure temporary allocation separately. Reuse scratch space only within a
proven lifetime and execution context. Exercise recursive calls, re-entry and
early exits. Interpreter wins should be reported separately from compiler
build time, suite execution and generated-code throughput.

## 21 December implementation boundaries

The HIR liveness pass independently scans runtime definition exports after
the worklist finishes. It checks retained names against declarations even
in release builds. Keeping all names satisfies the check. Trait defaults,
implementation bodies and compile-time definitions have separate lowering
rules. The check covers explicit roots only. A complete independent
transitive edge check remains open.

The collection regression also checks that a declared growth operation
prevents automatic preallocation from bypassing that operation. The
prepared GPU regression changes host inputs after upload, then checks the
original result after 100 executions. This checks which values are visible.
It does not measure transfer bytes or dispatch time.

## 22 December — Batch 15

* **Rattle** inspired the independent [reachability check](defn-liveness.md#checked-reachability).
  A guard-only dependency exposed an actual omission. The negative control
  also removes an initializer seed before the worklist starts.
* **Goose** motivates tying capacity evidence to the exact receiver. Keep
  same-type siblings conservative until the emitter consumes the same
  binding identity as the proof. A diagnostic candidate alone cannot
  authorize removing a guard.
* **Vx** motivates measuring transfers across launches. A prepared buffer
  can stay resident while a changing scalar still needs an upload. Device
  traces must count both directions, including initial upload and readback.
* **Plush** motivates cheap interpreter projections. Borrow uninterrupted
  product fields from the current binding and clone only the selected
  value. Charge fuel for every field expression. An alias, port, pointer
  or computed receiver takes the ordinary evaluation path. Never retain a
  position across reads or infer a type-wide layout from one product.

Escape and retention analysis now borrow the current parameters and
statements for one fixed point. The Rust lifetime prevents a mutable body
rewrite from sharing the old index. The compiler recomputes summaries
afterward. No persistent cache or syntax change is involved.
See [measurements and remaining questions](../plans/2026-12-22-203100-batch-fifteen.md).

## 22 December — Batch 16

* **Rattle** inspired the negative control that removes an implicit print
  helper from the live set. The HIR audit must catch it. Arena leaf
  analysis separately uses the exhaustive AST visitor for calls, including
  guards and wait expressions.
* **Goose** motivates preserving the receiver identity check. A shared
  element type alone cannot prove that a sibling's capacity is sufficient.
* **Vx** motivates tracing synchronization alongside transfers. Batching
  waits requires evidence that host reads, buffer reuse and error handling
  remain ordered across every skipped wait.
* **Plush** inspired avoiding temporary storage for a single intervening
  product field. Deeper chains still use iterative traversal and evaluation
  charges the same fuel. No cached offset survives a change of binding.

See the [Batch 16 checks](../plans/2026-12-22-223031-batch-sixteen.md).

## 24 December — proof-efficiency inventory and the accel fallback

The 2026-12-24 benchmark-validity re-baseline and IR follow-up produced a
canonical map of how the prior-art mechanisms become Briev proof
consumers:

- [Proof Efficiency Inventory](proof-efficiency-inventory.md) — the complete
  proof-family catalogue (F1–F17), HIR fact-layer blueprint, proof-deficit
  census, win catalogue, soundness rules, and machinery map.
- [2026-12-24 proof-efficiency programme](../plans/2026-12-24-102621-proof-efficiency-programme.md)
  — work packages PE-0…PE-9, gates, sequencing, and acceptance criteria.

Concrete evidence recorded there: `nbody_newton_accel` (11.44× C) runs its
CPU fallback as one work item per reactor firing with a per-item verdict
check and `briev_accel_invalidate_resident`; the same source with
`async accel node` changed to `async node` emits the counted loop and runs
in 0.103–0.139 s versus C's 0.1276 s, identifying the missing consumer as
the loop/ACCEL lowering rather than an algorithmic difference. This is the
Vx lesson applied: transfer/launch legality and cost are lane-scoped, and
the CPU lane must inherit the host-loop lowering and cost check. Goose's
loop shaping (`optimize_loops.h`) is the model for recording validity facts
on the restatement; Rattle's independent claim verification is the model
for checking “folded to O(1)” on both lanes; Plush's resolve-once guarded
fast path is the model for hoisting the invariant verdict out of the item
loop.

No upstream code was incorporated; pinned links and attribution remain in
the sections above.
