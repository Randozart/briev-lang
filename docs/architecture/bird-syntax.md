<!-- SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception -->
# Writing BIRD — Briev Intermediate Representation Dialect

**Proposed syntax · 1 January 2027** · [Architecture and delivery sequence](bird.md) · [Design record](../plans/2027-01-01-031422-bird-readable-syntax.md)

BIRD should let someone follow a computation by reading down the page.
Name an intermediate when it helps explain a choice. Expand the same
computation when you need to inspect every value, edge or proof.

These are design examples. Briev has no BIRD reader, emitter or CLI at
`59e42e8cd`. The [Briev SPEC](../../spec/SPEC.md) governs existing languages.
The examples below refine the earlier `fn`, `%value` and `return` sketch
in the architecture document. They propose `defn`, plain names and `term`
as the common spelling in both compact and expanded BIRD.

[Arithmetic](#one-function-at-four-levels) · [Branches](#branches-and-block-parameters) ·
[Loops](#loops-and-back-edges) · [Types](#types-widths-and-arithmetic-contracts) ·
[Memory](#addresses-loads-and-stores) · [Proofs](#facts-and-evidence) ·
[Vectors](#vectors-and-broadcasting) · [Transactions](#transactions-and-observable-state) ·
[Targets](#target-specialization) · [Views](#one-graph-four-views)

## One function at four levels

Start with Briev source.

```briev
defn calculate(a: Int, b: Int) -> Int {
    term (a + b) * 8;
};
```

For this comparison assume a 64-bit integer representation with wrapping
operations. A different source contract must survive lowering. For example,
checked overflow would need an observable failure path.

### LLVM IR for comparison

```llvm
define i64 @calculate(i64 %a, i64 %b) {
entry:
    %sum = add i64 %a, %b
    %result = mul i64 %sum, 8
    ret i64 %result
}
```

### BIRD computation

An expanded listing names every result. Each assignment introduces one
immutable SSA value. The function header supplies the operand widths.

```bird
defn calculate(a: i64, b: i64) -> i64 {
    sum = add a, b;
    result = mul sum, 8;
    term result;
};
```

Keep the useful intermediate and put the final operation at its use.

```bird
defn calculate(a: i64, b: i64) -> i64 {
    sum = add a, b;
    term mul sum, 8;
};
```

Or show the entire calculation as a pipeline.

```bird
defn calculate(a: i64, b: i64) -> i64 {
    term a |> add b |> mul 8;
};
```

All three forms define the same two operations. With inputs 2 and 3,
the first result is 5 and the second is 40. The printer can omit names
without removing operations. The optimizer needs a separate justification
to combine or remove them.

### Portable BAD and one machine realization

An illustrative [BAD](bad-dialect.md) instruction fragment after strength
reduction uses symbolic operands. The surrounding function supplies the
bindings, entry and return convention.

```bad
ADD.64 result, a, b
SHL.64 result, result, 3
```

One possible x86-64 System V function body, in Intel syntax, is shown below.

```asm
lea rax, [rdi + rsi]
shl rax, 3
ret
```

Here the ABI supplies the arguments in RDI and RSI and receives the result
in RAX. The multiplication can become a shift because both produce the
same low 64 bits. Its profitability depends on the target and surrounding
uses. No particular register assignment or opcode follows from BIRD alone.

## Reading rules

- A function begins in its outer body. A named block has typed parameters,
  a body and a terminator. Braces delimit bodies. A semicolon closes each
  statement and each braced declaration in these examples.
- `name = operation lhs, rhs;` defines a value. `name: type = expression;`
  also constrains its type. Bare names refer to values, never physical
  registers. Parameters and definitions must be unique within their scope.
- `term expression;` returns a value. `jump block(arguments);` supplies
  values to a successor in the same function. A jump does not push a
  return address. Block names and callable names have separate roles.
- A pipeline threads its result into the **first** operand of the next
  stage. `a |> sub b |> sub c` means `(a - b) - c`. The token `|>` must
  be contiguous. A leading pipe continues the previous expression until
  its terminating semicolon. Parenthesize nested expressions when needed.
- Start with pure binary stages. Evaluate operands once in source order.
  Never inline a shared value twice, move work across an effect or change
  when a trap can occur. Give such values explicit names. A compact stage
  still receives a stable identity in the expanded listing.
- Only omit a type, width or arithmetic contract that the reader can
  recover uniquely. A versioned module must carry any defaults needed
  by its compact text. All examples are excerpts from such a context.
  Ambiguity is a diagnostic. Host word size is never a tie-breaker.

## Branches and block parameters

LLVM records the incoming value for each predecessor in a PHI instruction.

```llvm
define i64 @maximum(i64 %a, i64 %b) {
entry:
    %cmp = icmp sgt i64 %a, %b
    br i1 %cmp, label %left, label %right

left:
    br label %result

right:
    br label %result

result:
    %value = phi i64 [%a, %left], [%b, %right]
    ret i64 %value
}
```

BIRD puts the chosen value on the outgoing edge. The receiving block
declares the value it needs.

```bird
defn maximum(a: i64, b: i64) -> i64 {
    when {
        a > b => jump result(a),
        _     => jump result(b),
    };

    result(value: i64) {
        term value;
    };
};
```

Read `when` top to bottom. Require pure Boolean guards and stop at the first true arm. The final `_` is the
fallback. Require an exhaustive terminator, with one final fallback in
the initial subset. The arrows separate guards from actions, commas
separate arms and the closing brace takes a semicolon. A block declaration
after a terminator defines a destination. Execution never falls into it.

Both edges target `result`, with one `i64` argument each. A backend using
predecessor-indexed PHIs can introduce distinct predecessor blocks, as in
the LLVM example, or use a select where legal. It must preserve the two
edge values even when the source and destination blocks are identical
for both edges.

After proving the signed comparison and tie behavior equivalent, an
optimizer could recognize the following operation.

```bird
defn maximum(a: i64, b: i64) -> i64 {
    term max a, b;
};
```

This changes the graph. The backend remains free to use a branch,
conditional move or dedicated instruction. Floating-point maximum would
need additional rules for NaNs and signed zero.

## Loops and back edges

The loop carries the index and running total as arguments. The entry
edge supplies the initial pair. The back edge supplies the next pair.

```bird
defn sum(n: u64) -> u64 {
    jump loop(0, 0);

    loop(i: u64, total: u64) {
        when {
            i >= n => jump done(total),
            _      => jump next(i, total),
        };
    };

    next(i: u64, total: u64) {
        value = add total, i;
        index = add i, 1;

        jump loop(index, value);
    };

    done(result: u64) {
        term result;
    };
};
```

The two parameters spelled `i` are distinct definitions local to their
respective blocks. The function parameter `n` dominates the entire loop.
Jump arguments are evaluated against the current bindings before the
successor receives any of them.

A shorter form permits pure expressions in jump arguments and a direct
return in a guard arm.

```bird
defn sum(n: u64) -> u64 {
    jump loop(0, 0);

    loop(i: u64, total: u64) {
        when {
            i >= n => term total,
            _      => jump loop(i + 1, total + i),
        };
    };
};
```

For `n = 3`, the successive pairs are `(0, 0)`, `(1, 0)`, `(2, 1)`
and `(3, 3)`. For zero the function returns immediately. Using the new
index in the second argument would incorrectly yield 6 for the first
case. The compact example also removes forwarding blocks. Expanding
expressions alone need not recreate those blocks. Preserve block
identities in a lossless view and record control-flow simplification
as a separate pass.

## Types, widths and arithmetic contracts

```bird
a: i32 = 42;
b: u64 = 128;
c: f32 = 3.14;
d: bool = true;
```

Use signed and unsigned fixed-width integers, explicit floating-point
formats and a logical Boolean. Resolve a literal against its context and
check representability. Specify rounding for decimal floats and preserve
the exact resolved bit pattern during serialization. A Boolean's storage
width belongs to layout and ABI decisions.

The following lines are **alternative** definitions. Here `a` and `b`
are both `i32`. The mixed `i32` and `u64` declarations above would require
an explicit conversion before addition.

```bird
sum = add a, b;
sum = add.32 a, b;
sum = add.wrap.32 a, b;
sum = add.checked.32 a, b;
sum = add.sat.32 a, b;
sum = add.exact.32 a, b;
```

| Spelling | Contract | Example at signed maximum plus one |
|---|---|---|
| `add` | Infer the already resolved contract and width | Depends on the enclosing contract |
| `add.32` | Require 32-bit operands and result | Preserve the enclosing overflow behavior |
| `add.wrap.32` | Reduce modulo 2³² | −2147483648 |
| `add.checked.32` | Preserve the defined overflow failure | Take the failure path |
| `add.sat.32` | Clamp to the representable range | 2147483647 |
| `add.exact.32` | Require independently validated evidence of no overflow | Reject this use |

A width suffix constrains the operation. It supplies neither a cast nor a
signedness change. The earlier `add.wrap.u32` sketch combines signedness
and width in one token. The proposed readable form uses `add.wrap.32`
with `u32` operands. Adopt a single canonical spelling before version 1.

An optimizer may remove a checked failure edge after proving it unreachable.
Keep the proof dependency available for inspection. An unproved `exact`
must never become an unchecked assumption. The precise checked-failure
surface, explicit conversions, shift counts and division edge cases need
a decision before those operations enter the reader.

## Addresses, loads and stores

Take an array of 32-bit integers, increment one element and write it back.
An LLVM fragment with a valid in-bounds address and four-byte alignment
could read as follows.

```llvm
%ptr = getelementptr inbounds i32, ptr %array, i64 %index
%val = load i32, ptr %ptr, align 4
%new = add i32 %val, 1
store i32 %new, ptr %ptr, align 4
```

The proposed expanded BIRD separates forming an address from accessing it.

```bird
address = addr array[index];
value = load address;
result = add value, 1;
store address, result;
```

A compact rendering can show indexing at the point of use.

```bird
value = load array[index];
store array[index], value + 1;
```

Use this abbreviation only when the base, index and address calculation
are stable and the same checks occur at the same observable points. Keep
the explicit address when computing it twice would repeat a trap, repeat
an effect or select a different allocation. Element indexing uses the
resolved element layout. It does not silently reinterpret indices as byte
offsets. `addr` itself reads no element.

Explicit memory forms expose width in bits and alignment in bytes.

```bird
value = load.32.align(4) address;
store.32.align(4) address, value;
```

The second pair illustrates access properties alone. It writes the loaded
value unchanged. The reader must validate alignment against known facts
or a required check. A claimed alignment cannot create evidence.

| Information retained even when hidden | Why a consumer needs it |
|---|---|
| Allocation identity, address space, extent and element layout | Validate address arithmetic and bounds |
| Alignment, access width and initialization | Decide whether the bytes can be read or written |
| Aliasing, permissions, ownership and lifetime | Prevent stale reads, invalid writes and use after release |
| Ordering, atomicity and volatility | Preserve synchronization and externally observable accesses |

A load, addition and store do not imply an atomic increment. A backend
must justify any fusion. Give atomics and volatile accesses explicit
semantics before accepting compact forms for them.

## Facts and evidence

A precondition describes an obligation at entry.

```bird
defn read(data: slice<i32>, index: u64) -> i32 {
    [index < data.length]

    address = addr data[index];
    term load address;
};
```

Since `index` is unsigned, the upper bound suffices for the numeric index
test. Slice validity, initialization and lifetime are separate obligations.
The calling convention must establish the precondition by verification or
a retained check at the boundary, including external entry points.

A named fact shows exactly which use consumes the condition.

```bird
defn read(data: slice<i32>, index: u64) -> i32 {
    fact bounds = index < data.length;

    address = addr data[index] using bounds;
    term load address;
};
```

This is an annotated excerpt of the same function. The entry obligation
remains in its contract. `fact` names a proposition and `using` records a
dependency. The fact alone cannot replace a missing precondition. A
standalone serialization must include the obligation and its provenance.

```bird
evidence {
    bounds {
        origin = precondition;
        subject = index;
        limit = data.length;
        status = proven;
    };
};
```

The evidence view is a report. On import, revalidate the claim against
the function revision, value versions, allocation identity, control-flow
region and current extent. Editing `status = proven` cannot authorize
removal of a check. A proof about a different slice of equal length is
insufficient to authorize an access to this allocation.

**A useful disproof test.** Resize the slice through an alias on one
incoming edge, then join the paths before the load. The old bound must
be invalidated, re-established or checked at use. The annotated view
should identify the invalidating write and explain the retained check.
Apply the same approach to purity, non-aliasing, lifetime and vectorization.

## Vectors and broadcasting

A scalar stage operand can broadcast to all lanes of a known vector shape.

```bird
defn brighten(pixels: vec<16, u8>) -> vec<16, u8> {
    term pixels |> add.sat 20;
};
```

With unsigned byte lanes, 10 becomes 30 and 250 becomes 255. Wrapping
would turn the latter into 14. Prefer the compact scalar literal when the
lane type is unambiguous. Broadcast evaluates the scalar once. A vector
operand must match the lane count and element type unless an explicit
conversion changes them.

```bird
defn transform(
    position: vec<4, f32>,
    velocity: vec<4, f32>,
    delta: f32
) -> vec<4, f32> {
    term velocity
        |> mul delta
        |> add position;
};
```

Lane `i` computes `velocity[i] * delta + position[i]`. In strict mode
round the product before performing the addition. A fused multiply-add
can round once and change the answer. Require an explicit contraction
permission or a proof that the difference is unobservable. Preserve
the contract for NaNs, signed zero, subnormals and floating exceptions.

| Target | Possible realization, subject to feature and semantic checks |
|---|---|
| x86-64 | SSE or AVX arithmetic, FMA when permitted |
| AArch64 | NEON or predicated SVE |
| RISC-V | RVV with explicit vector length, or scalar expansion |
| WebAssembly | SIMD128 or scalar expansion |
| PTX | Per-thread arithmetic or mapped lanes where the execution model permits it |

These are selection candidates. A logical four-lane vector makes no
promise of four hardware threads. Scalable vectors must preserve logical
extent, and a disabled lane must never acquire a faulting access merely
because the backend evaluated a wider group. The [BAD ledger](bad-portability-ledger.md)
should distinguish broadcasts, scalar expansion and measured register reuse.

## Transactions and observable state

Keep computation and the point at which writes become visible distinct.

```bird
txn deposit(account: ref<Account>, amount: i64) {
    balance = load account.balance;
    updated = add.checked balance, amount;

    commit {
        store account.balance, updated;
    };
};
```

An expanded view can display the observed state and proposed transition.

```bird
txn deposit(account: ref<Account>, amount: i64) {
    before = observe account.balance;
    after = add.checked before, amount;

    transition account.balance {
        before => after,
    };

    commit;
};
```

Here `observe` identifies the incoming version. The arrow pairs the
observed value with its candidate replacement. `transition` stages that
replacement. Only a successful `commit` publishes it. In this example a
balance of 10 and a deposit of 7 publish 17. Overflow must follow the
checked failure path without publishing a partial update.

The two views can be equivalent only if both retain the same snapshot,
permissions, guards, conflicts, failure and retry behavior. The compact
load must refer to the same observation. Neither spelling selects a lock,
a hardware transaction or a retry policy. HIR supplies the source
transaction's semantics. Resolve nesting, ordering, aborts, external effects
and reactive scheduling before accepting this family.

These boundaries make it possible to reason about redundant writes,
transaction fusion, scheduling and parallel execution. Reject a rewrite
if an observer could see another state, miss a notification, lose a write
or encounter a different failure.

## Target specialization

Reserve a possible escape hatch for source-directed choices.

```bird
defn scale(value: i32) -> i32 {
    target {
        default: term mul value, 8;
        x86_64: term shl value, 3;
        aarch64: term shl value, 3;
    };
};
```

This example assumes wrapping 32-bit arithmetic and a bitwise left shift
with count three. For `0x20000000`, wrapping multiplication yields zero.
A checked multiply overflows and the plain shift cannot replace it.

Use the matching target row when available and `default:` otherwise,
regardless of its textual position. A target selector is resolved during
lowering. A runtime `when` chooses an edge during execution. Diagnose
ambiguous selectors, missing applicable rows, incompatible result types,
unavailable required features and contradictory constraints. Verify every
row against the function contract. Preserve explicit choices through
lowering or explain why they cannot be honored.

The initial portable subset should leave instruction selection, register
pins, repinning, clobbers and ABI details to [BAD](bad-progressive-specialization.md).
Admit BIRD target rows only if an actual consumer needs to preserve a
decision before reaching that layer. The example uses the current
`target` and colon convention. The arrows in `when` and `transition`
have separate grammatical roles.

## One graph, four views

Make a verified, typed graph the common source for all renderings.
Keep the graph revision fixed while changing views. Selecting an
optimization pass or a different target is a separate action.

| View | Intended reader | Information shown |
|---|---|---|
| Compact | Someone reading or writing computation | Meaningful names, inline single-use values, pipelines, inferred types |
| Expanded | Compiler and tooling authors | Every definition, operand, type, arithmetic contract, block parameter and edge |
| Annotated | Someone reviewing an optimization | Origins, facts, premises, consumers, invalidations and retained checks |
| Lowered | Backend developers and assembly learners | Corresponding BAD stages, target features, register choices, spills, costs and machine instructions |

Proposed inspection commands, once an emitter exists, are shown below.

```bash
brievc emit program.bv --bird
brievc emit program.bv --bird --expanded
brievc emit program.bv --bird --facts
brievc emit program.bv --bird --lowering
```

The default would be compact. An annotated or lowered listing should
carry or reference the canonical graph and its revision. An assembly
listing alone cannot reconstruct optimized-away values or validate a
proof. A view is lossless only when its graph and required context can
be recovered. If a reader lacks that context, identify the listing as
inspection-only. Do not silently import a partial program.

### Round-trip requirements

1. Give each module a format version and record relevant defaults and
   target assumptions. Reject unsupported versions and unknown operations.
2. Parse into typed blocks. Resolve names, check dominance and edge
   arguments, verify effects and validate each proof consumer.
3. Print deterministic expanded text. Parsing and reprinting it must
   reach a stable fixed point, including signedness and failure behavior.
4. Compact and re-expand the same graph. Compare definitions and edges
   up to consistent renaming. Preserve a mapping for hidden temporaries,
   source spans and diagnostic locations. Avoid rewrites that duplicate
   an operation or change the graph merely to improve presentation.
5. Associate evidence and lowering reports with the graph and target
   revision that produced them. Invalidate stale reports after edits.
   Compare optimized graphs by observable behavior and proof obligations
   separately from serialization tests.

### AssemBLOCK walkthrough

Open `calculate(2, 3)` and select the multiplication. Compact mode
highlights `|> mul 8`. Expanded mode reveals the input `sum = 5` and
the result 40. The evidence view explains the wrapping identity. The
lowered view connects that same operation to a possible `SHL` and
physical destination. Switch targets while preserving selection through
the origin map. Where instructions are fused, display all contributing
values. Mark predicted choices separately from observed output.

Change the contract to checked multiplication and try a value whose
product overflows. The old proof should disappear, the failure edge
should become visible and the editor should explain why a plain shift
is insufficient. This exercise is a concrete acceptance test for the
first interactive consumer.

## Decisions before implementation

Start with the pure integer subset in the [delivery sequence](bird.md#delivery-sequence).
Use explicit operations and block parameters as the initial reference
form. Add abbreviations only when they have one verified expansion.

| Decision | Required counterexample or test |
|---|---|
| Version header, identifier escaping and canonical type spelling | Repeated printing is stable across module order and generated-name collisions |
| Width inference, signedness and explicit conversions | Reject mixed widths, ambiguous literals and contradictory suffixes |
| Operations and pipelines | Preserve SUB order, reject wrong arity, distinguish bitwise OR and a pipe, and keep a shared producer single |
| Blocks and guards | Reject wrong argument counts, missing terminators, non-dominating uses and duplicate block names. Test overlapping guards and a missing fallback |
| Checked and exact operations | Exercise overflow at both signed bounds. Reject forged evidence and a proof from a previous revision |
| Memory and transactions | Preserve traps, access order, alias invalidation, atomic visibility and notification counts |
| SIMD and floating point | Compare every lane, including tails and masked inputs. Include a case where contraction changes the answer |
| Target rows and inspection | Diagnose unsupported choices, select fallback deterministically and reject a stale lowering report |

These decisions remain open for the language design process. No filename
extension, binary encoding, stable public API or replacement of LLVM is
implied by the proposed notation.
